//! An action or a place listed on a page, such as the welcome page.

use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, StyleRefinement,
    Styled, Window, div,
};

use crate::form::FieldSize;
use crate::keys::Shortcut;
use crate::zoom::{crisp, zoomed};

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// What a link row shows at its end.
enum End {
    Keys(SharedString),
    Detail(SharedString),
}

/// A 28 px row that reads as a link, with the shortcut of the action or a
/// muted detail such as a folder's parent at its end.
///
/// ```ignore
/// LinkRow::new("start-0", "Open Folder…")
///     .keys("Ctrl+K Ctrl+O")
///     .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
/// ```
#[derive(IntoElement)]
pub struct LinkRow {
    id: ElementId,
    label: SharedString,
    end: Option<End>,
    on_click: Option<Handler>,
    style: StyleRefinement,
}

impl LinkRow {
    /// A row with `label`; `id` must be unique among the rows of a window.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            end: None,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    /// The shortcut of the action, drawn as key caps. Nothing is drawn for
    /// an empty one.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        let keys = keys.into();
        self.end = (!keys.is_empty()).then_some(End::Keys(keys));
        self
    }

    /// Muted text, cut off when the row is narrow.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.end = Some(End::Detail(detail.into()));
        self
    }

    /// Runs `handler` on a click, or on Enter or Space while focused.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl Styled for LinkRow {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for LinkRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (hover, active, muted) = (theme.list_hover, theme.list_active, theme.muted_foreground);
        let end: Option<AnyElement> = self.end.map(|end| match end {
            End::Keys(keys) => Shortcut::new(&keys).into_any_element(),
            End::Detail(detail) => div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(muted)
                .child(detail)
                .into_any_element(),
        });
        div()
            .id(self.id)
            .flex()
            .items_center()
            .justify_between()
            .h(crisp(FieldSize::Medium.height()))
            .px(zoomed(FieldSize::Medium.inset()))
            .gap_4()
            .rounded(theme.radius)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(theme.link)
                    .child(self.label),
            )
            .children(end)
            .when_some(self.on_click, |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .refine_style(&self.style)
    }
}
