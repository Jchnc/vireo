//! An entry of the status bar or of a small toolbar.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled, Window, div, px,
};

use crate::form::FieldSize;
use crate::keys::{shortcut_tooltip, tooltip};

/// Size of the icons of an entry.
const ICON: f32 = 13.0;

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type TooltipBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// An icon and some text or other content that fills the height of its bar,
/// or with [`chip`](Self::chip) sits rounded in a toolbar. It is quiet until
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
    tooltip: Option<TooltipBuilder>,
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

    /// Rounded and as tall as a small button instead of as tall as the bar,
    /// for toolbars of a panel.
    #[must_use]
    pub fn chip(mut self) -> Self {
        self.chip = true;
        self
    }

    /// What the entry shows under the pointer after a short delay.
    #[must_use]
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(Rc::new(tooltip(text)));
        self
    }

    /// A tooltip with the shortcut of the action drawn as key caps.
    #[must_use]
    pub fn tooltip_with_keys(
        mut self,
        text: impl Into<SharedString>,
        keys: impl Into<SharedString>,
    ) -> Self {
        self.tooltip = Some(Rc::new(shortcut_tooltip(text, keys)));
        self
    }

    /// A tooltip of any shape, such as one with several lines.
    #[must_use]
    pub fn tooltip_view(
        mut self,
        build: impl Fn(&mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.tooltip = Some(Rc::new(build));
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
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, active, foreground) = (theme.list_hover, theme.list_active, theme.foreground);
        let color = self.icon_color.unwrap_or(theme.muted_foreground);
        let radius = (theme.radius - px(2.0)).max(px(2.0));
        let clickable = self.on_click.is_some();
        div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .px_2()
            .gap_1()
            .whitespace_nowrap()
            .when(self.chip, |el| {
                el.h(px(FieldSize::Small.height())).rounded(radius)
            })
            .when(!self.chip, Styled::h_full)
            .when(clickable, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(hover).text_color(foreground))
                    .active(move |style| style.bg(active))
            })
            .when_some(self.icon, |el, icon| {
                el.child(icon.with_size(px(ICON)).flex_none().text_color(color))
            })
            .children(self.children)
            .when_some(self.tooltip, |el, build| {
                el.tooltip(move |window, cx| build(window, cx))
            })
            .when_some(self.on_click, |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .refine_style(&self.style)
    }
}
