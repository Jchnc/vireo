//! An entry of the status bar or of a small toolbar.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, RenderOnce, StatefulInteractiveElement as _, StyleRefinement, Styled, Window,
    div,
};

use crate::focus::FocusRing as _;
use crate::form::FieldSize;
use crate::tip::{self, Tip};
use crate::zoom::{crisp, zoomed};

/// How tall the status bar is, before the zoom: the height of its entries,
/// and what the popups that hang low in the window keep clear of.
pub const STATUS_BAR_HEIGHT: f32 = 24.0;

/// Size of the icons of an entry.
const ICON: f32 = 13.0;

/// How much shorter than its bar an entry of the status bar is, so that the tint under the
/// pointer is a rounded chip inset from the edges of the bar instead of a block that touches
/// them.
const BAR_INSET: f32 = 4.0;

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// An icon and some text or other content that sits rounded and inset in the height of its
/// bar, or with [`chip`](Self::chip) as tall as a small button in a toolbar. It is quiet until
/// it is given an [`on_click`](Self::on_click): then it lights under the
/// pointer.
///
/// ```ignore
/// StatusItem::new("branch")
///     .icon(IconName::GitBranch)
///     .child(name)
///     .tooltip("Checkout to…")
///     .on_click(|_, window, cx| window.dispatch_action(Box::new(CheckoutBranch), cx))
/// ```
#[derive(IntoElement)]
pub struct StatusItem {
    id: ElementId,
    icon: Option<Icon>,
    icon_color: Option<Hsla>,
    chip: bool,
    focusable: bool,
    truncate: bool,
    tooltip: Option<Tip>,
    on_click: Option<Handler>,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl StatusItem {
    /// An entry; `id` must be unique among the elements of a window.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            icon: None,
            icon_color: None,
            chip: false,
            focusable: false,
            truncate: false,
            tooltip: None,
            on_click: None,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    /// The icon before the content, muted.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Draws the icon in `color`, as a warning asks.
    #[must_use]
    pub fn icon_color(mut self, color: Hsla) -> Self {
        self.icon_color = Some(color);
        self
    }

    /// As tall as a small button instead of as tall as the status bar, for toolbars of a
    /// panel.
    #[must_use]
    pub fn chip(mut self) -> Self {
        self.chip = true;
        self
    }

    /// Lets Tab reach the entry, which then rings when focused from the keyboard.
    #[must_use]
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// Lets the entry give way when its bar is too narrow for it: the text is cut short with an
    /// ellipsis, and the icon stays. For text; other content is only cut off.
    #[must_use]
    pub fn truncate(mut self) -> Self {
        self.truncate = true;
        self
    }

    /// What the entry shows under the pointer after a short delay: a text
    /// or a [`Tip`] with keys, details and a copy button.
    #[must_use]
    pub fn tooltip(mut self, tip: impl Into<Tip>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    /// Makes the entry a button.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl Styled for StatusItem {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for StatusItem {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for StatusItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, active, foreground) = (theme.list_hover, theme.list_active, theme.foreground);
        let ring = theme.ring;
        let color = self.icon_color.unwrap_or(theme.muted_foreground);
        let radius = (theme.radius - zoomed(2.0)).max(zoomed(2.0));
        let clickable = self.on_click.is_some();
        let truncate = self.truncate;
        let item = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .px_2()
            .gap_1()
            .whitespace_nowrap()
            .rounded(radius)
            .map(|el| {
                if truncate {
                    el.flex_shrink(1.0).min_w_0().overflow_hidden()
                } else {
                    el.flex_none()
                }
            })
            .h(crisp(if self.chip {
                FieldSize::Small.height()
            } else {
                STATUS_BAR_HEIGHT - BAR_INSET
            }))
            .when(clickable, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(hover).text_color(foreground))
                    .active(move |style| style.bg(active))
            })
            .when(self.focusable, |el| el.tab_index(0).focus_ring(ring))
            .when_some(self.icon, |el, icon| {
                el.child(icon.with_size(zoomed(ICON)).flex_none().text_color(color))
            })
            .map(|el| {
                if truncate {
                    el.child(div().min_w_0().truncate().children(self.children))
                } else {
                    el.children(self.children)
                }
            });
        let item = match self.tooltip {
            Some(tip) => tip::attach(item, &self.id, tip, window, cx),
            None => item,
        };
        item.when_some(self.on_click, |el, handler| {
            el.on_click(move |event, window, cx| handler(event, window, cx))
        })
        .refine_style(&self.style)
    }
}
