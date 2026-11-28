//! A button with an arrow beside it that opens more ways to do the same thing.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div,
};
use gpui_kit::{StyleRefinement, assets::IconName};

use super::size::FieldSize;
use super::tone::{BUSY_OPACITY, Tone};
use crate::focus::FocusRing as _;
use crate::menu::{DropdownMenuExt as _, Menu};
use crate::tip::{self, Tip};
use crate::zoom::{crisp, zoomed};

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type MenuBuilder = Rc<dyn Fn(&mut Window, &mut App) -> Menu>;

/// The main action as a filled button, and beside it an arrow that opens a menu of variations.
///
/// The arrow stays usable while the button is [disabled](Self::disabled): the menu may offer
/// what the button cannot do.
///
/// ```ignore
/// SplitButton::new("commit", "Commit")
///     .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx)))
///     .menu(|_, _| Menu::new().item(MenuItem::new("Commit & Push")))
/// ```
#[derive(IntoElement)]
pub struct SplitButton {
    id: ElementId,
    label: SharedString,
    size: FieldSize,
    icon: Option<Icon>,
    disabled: bool,
    busy: bool,
    tooltip: Option<Tip>,
    menu_tooltip: Tip,
    on_click: Option<Handler>,
    menu: Option<MenuBuilder>,
    style: StyleRefinement,
}

impl SplitButton {
    /// A button of the medium size; `id` must be unique in the window.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            size: FieldSize::Medium,
            icon: None,
            disabled: false,
            busy: false,
            tooltip: None,
            menu_tooltip: Tip::new("More Actions"),
            on_click: None,
            menu: None,
            style: StyleRefinement::default(),
        }
    }

    /// As tall as a field of `size`: 24, 28 (the default) or 32 px.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Fades the button and ignores clicks on its main part. A [`tooltip`](Self::tooltip) can
    /// still say why.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows that the action is running: the button fades and ignores clicks, and the arrow no
    /// longer opens its menu, so the action cannot be started twice.
    #[must_use]
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// What the main part says under the pointer after a short delay.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Tip>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// What the arrow says under the pointer; `More Actions` by default.
    #[must_use]
    pub fn menu_tooltip(mut self, tooltip: impl Into<Tip>) -> Self {
        self.menu_tooltip = tooltip.into();
        self
    }

    /// Runs `handler` when the main part is clicked.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// The menu the arrow opens, built anew each time it opens.
    #[must_use]
    pub fn menu(mut self, build: impl Fn(&mut Window, &mut App) -> Menu + 'static) -> Self {
        self.menu = Some(Rc::new(build));
        self
    }
}

impl Styled for SplitButton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SplitButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tone = Tone::of(theme);
        let size = self.size;
        let radius = theme.radius;
        let inert = self.disabled || self.busy;
        // The same fills as a primary button; one that cannot be used goes neutral, as it does.
        let (fill, text) = if self.disabled {
            (tone.inert_fill(), tone.muted)
        } else {
            (tone.accent, tone.accent_text)
        };
        let shades = Tone::solid(fill);
        let seam = text.opacity(0.35);
        let child =
            |name: &'static str| ElementId::NamedChild(Arc::new(self.id.clone()), name.into());
        let (main_id, arrow_id) = (child("main"), child("arrow"));

        let mut main = div()
            .id(main_id.clone())
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_center()
            .gap(zoomed(size.gap()))
            .px(zoomed(size.inset() + 4.0))
            .rounded_l(radius)
            .whitespace_nowrap()
            .when(!inert, |el| {
                el.cursor_pointer()
                    .tab_index(0)
                    .focus_ring(text)
                    .hover(move |style| style.bg(shades.hover))
                    .active(move |style| style.bg(shades.pressed))
            })
            .when_some(self.icon, |el, icon| {
                el.child(icon.with_size(zoomed(size.icon())).flex_none())
            })
            .child(self.label);
        if let Some(handler) = self.on_click.filter(|_| !inert) {
            main = main.on_click(move |event, window, cx| handler(event, window, cx));
        }
        let main = match self.tooltip {
            Some(tip) => tip::attach(main, &main_id, tip, window, cx).into_any_element(),
            None => main.into_any_element(),
        };

        let arrow = div()
            .id(arrow_id.clone())
            .h_full()
            .w(crisp(size.height()))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_r(radius)
            .when(!self.busy, |el| {
                el.cursor_pointer()
                    .tab_index(0)
                    .focus_ring(text)
                    .hover(move |style| style.bg(shades.hover))
                    .active(move |style| style.bg(shades.pressed))
            })
            .child(Icon::new(IconName::ChevronDown).with_size(zoomed(size.icon())));
        let arrow = tip::attach(arrow, &arrow_id, self.menu_tooltip, window, cx);
        let arrow = match self.menu.filter(|_| !self.busy) {
            Some(build) => arrow
                .dropdown_menu(move |window, cx| build(window, cx))
                .into_any_element(),
            None => arrow.into_any_element(),
        };

        div()
            .flex()
            .items_center()
            .h(crisp(size.height()))
            .rounded(radius)
            .bg(fill)
            .text_color(text)
            .text_size(zoomed(size.text()))
            .font_weight(FontWeight::MEDIUM)
            .when(self.busy, |el| el.opacity(BUSY_OPACITY))
            .child(main)
            .child(div().w(zoomed(1.0)).h(zoomed(14.0)).flex_none().bg(seam))
            .child(arrow)
            .refine_style(&self.style)
    }
}
