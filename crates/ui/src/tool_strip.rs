//! The tools of a panel's header: a few icon buttons in a row, and the rest
//! behind a "…" button that opens them as a menu.
//!
//! A strip is given its tools in the order they matter and the room it has.
//! It draws as many buttons as the room holds, up to a limit the caller
//! sets, and moves the others into the menu, so a narrow panel loses buttons
//! one by one, from the end, and never clips or wraps them.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, Styled as _, Window, div,
};

use crate::form::{FieldSize, IconButton};
use crate::menu::{DropdownMenuExt as _, Menu, MenuItem};
use crate::tip::Tip;
use crate::zoom::zoomed;

/// How wide a button of the strip is, at a zoom of one.
const BUTTON: f32 = FieldSize::Small.height();
/// Space between two buttons, at a zoom of one.
const GAP: f32 = 2.0;

/// What a tool does when it is used.
type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// One tool of a [`ToolStrip`]: an icon, a name and what it does.
#[derive(Clone)]
pub struct Tool {
    id: &'static str,
    icon: IconName,
    label: SharedString,
    keys: Option<SharedString>,
    disabled: bool,
    run: Option<Run>,
}

impl Tool {
    /// A tool called `label`, drawn as `icon`. `id` tells it from the others of the strip.
    pub fn new(id: &'static str, icon: IconName, label: impl Into<SharedString>) -> Self {
        Self {
            id,
            icon,
            label: label.into(),
            keys: None,
            disabled: false,
            run: None,
        }
    }

    /// The shortcut of the tool, as in `Ctrl+Shift+E`, shown in its tip and beside its menu row.
    #[must_use]
    pub fn keys(mut self, keys: Option<String>) -> Self {
        self.keys = keys.map(SharedString::from);
        self
    }

    /// Dims the tool and makes it unavailable when `disabled`.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `run` when the tool is used.
    #[must_use]
    pub fn on_run(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.run = Some(Rc::new(run));
        self
    }

    /// Runs `run` on `view` when the tool is used, if it still exists.
    #[must_use]
    pub fn on_view<T: 'static>(
        self,
        view: &Entity<T>,
        run: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let view = view.downgrade();
        self.on_run(move |window, cx| {
            let _ = view.update(cx, |this, cx| run(this, window, cx));
        })
    }

    fn tip(&self) -> Tip {
        match &self.keys {
            Some(keys) => Tip::new(self.label.clone()).keys(keys.clone()),
            None => Tip::new(self.label.clone()),
        }
    }

    /// The tool as an icon button, for a header that draws its own row of them.
    pub fn button(&self) -> IconButton {
        let button = IconButton::new(self.id, self.icon)
            .size(FieldSize::Small)
            .tooltip(self.tip())
            .disabled(self.disabled);
        match self.run.clone() {
            Some(run) => button.on_click(move |_, window, cx| run(window, cx)),
            None => button,
        }
    }

    fn item(&self) -> MenuItem {
        let mut item = MenuItem::new(self.label.clone())
            .icon(self.icon)
            .disabled(self.disabled);
        if let Some(keys) = &self.keys {
            item = item.keys(keys.clone());
        }
        match self.run.clone() {
            Some(run) => item.on_click(move |window, cx| run(window, cx)),
            None => item,
        }
    }
}

/// How many tools of `total` are drawn as buttons: at most `wanted`, fewer
/// when `room` (in pixels at a zoom of one) cannot hold them and the "…"
/// button the others need.
pub fn inline_count(total: usize, wanted: usize, room: f32) -> usize {
    let width = |buttons: usize| {
        let more = usize::from(buttons < total);
        let drawn = buttons + more;
        // Counts as floats, which a few buttons never overflow.
        #[allow(clippy::cast_precision_loss)]
        let drawn_f = drawn as f32;
        drawn_f * BUTTON + (drawn_f - 1.0).max(0.0) * GAP
    };
    (0..=wanted.min(total))
        .rev()
        .find(|&buttons| width(buttons) <= room)
        .unwrap_or(0)
}

/// A row of tool buttons that hands the ones that do not fit to a menu.
///
/// ```ignore
/// ToolStrip::new("explorer-tools", tools).inline(3).room(width - 90.0)
/// ```
#[derive(IntoElement)]
pub struct ToolStrip {
    id: SharedString,
    tools: Vec<Tool>,
    wanted: usize,
    room: f32,
}

impl ToolStrip {
    /// A strip of `tools`, the most useful first. It draws all of them as
    /// buttons until told how many, or how much room, it has.
    pub fn new(id: impl Into<SharedString>, tools: impl IntoIterator<Item = Tool>) -> Self {
        Self {
            id: id.into(),
            tools: tools.into_iter().collect(),
            wanted: usize::MAX,
            room: f32::INFINITY,
        }
    }

    /// Draws at most `count` tools as buttons, however much room there is.
    #[must_use]
    pub fn inline(mut self, count: usize) -> Self {
        self.wanted = count;
        self
    }

    /// The width the strip may take, in pixels at a zoom of one.
    #[must_use]
    pub fn room(mut self, room: f32) -> Self {
        self.room = room;
        self
    }
}

impl RenderOnce for ToolStrip {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let shown = inline_count(self.tools.len(), self.wanted, self.room);
        let mut tools = self.tools;
        let rest: Rc<[Tool]> = tools.split_off(shown).into();
        let mut strip = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(zoomed(GAP))
            .children(tools.iter().map(Tool::button));
        if !rest.is_empty() {
            let more = div()
                .id(SharedString::from(format!("{}-more", self.id)))
                .child(
                    IconButton::new(
                        SharedString::from(format!("{}-more-button", self.id)),
                        IconName::Ellipsis,
                    )
                    .size(FieldSize::Small)
                    .tooltip("More Actions"),
                )
                .dropdown_menu(move |_, _| {
                    rest.iter()
                        .fold(Menu::new(), |menu, tool| menu.item(tool.item()))
                });
            strip = strip.child(more);
        }
        strip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_strip_draws_as_many_buttons_as_wanted() {
        assert_eq!(inline_count(6, 3, 400.0), 3);
        assert_eq!(inline_count(2, 3, 400.0), 2);
        assert_eq!(inline_count(0, 3, 400.0), 0);
    }

    #[test]
    fn a_narrow_strip_gives_buttons_up_to_the_menu_one_by_one() {
        // Three buttons and the "…" one take 4 * 24 + 3 * 2 = 102.
        assert_eq!(inline_count(6, 3, 102.0), 3);
        assert_eq!(inline_count(6, 3, 101.0), 2);
        assert_eq!(inline_count(6, 3, 76.0), 2);
        assert_eq!(inline_count(6, 3, 75.0), 1);
        assert_eq!(inline_count(6, 3, 50.0), 1);
        assert_eq!(inline_count(6, 3, 49.0), 0);
    }

    #[test]
    fn the_menu_button_alone_is_kept_when_nothing_else_fits() {
        assert_eq!(inline_count(6, 3, 24.0), 0);
    }

    #[test]
    fn a_strip_that_holds_everything_needs_no_menu_button() {
        // Two buttons and no "…" take 50, which three would not fit in.
        assert_eq!(inline_count(2, 3, 50.0), 2);
    }
}
