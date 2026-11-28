//! A square button that shows an icon.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Div, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Stateful, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Window, div,
};

use super::size::FieldSize;
use super::tone::{DISABLED_OPACITY, Shades, Tone};
use crate::focus::FocusRing as _;
use crate::menu::{DropdownMenu, DropdownMenuExt as _, Menu, Opened};
use crate::tip::{self, Tip};
use crate::zoom::{crisp, zoomed};

/// Side of the buttons in list rows.
const ROW_SIDE: f32 = 20.0;

/// Side and icon of the close buttons of tabs, which stand in a strip lower
/// than any row.
const TAB_SIDE: f32 = 16.0;
const TAB_ICON: f32 = 12.0;

/// The same in a pill, which is lower still.
const PILL_SIDE: f32 = 14.0;
const PILL_ICON: f32 = 10.0;

/// Where the button sits, which decides its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    /// On its own, as tall as a field of that size.
    Alone(FieldSize),
    /// In a list row, which is shorter than any field.
    Row,
    /// In a tab, which is shorter still.
    Tab,
    /// In a pill, the lowest tab.
    Pill,
    /// Inside a field of that size, clear of its border.
    Inside(FieldSize),
}

impl Fit {
    fn side(self) -> f32 {
        match self {
            Self::Alone(size) => size.height(),
            Self::Row => ROW_SIDE,
            Self::Tab => TAB_SIDE,
            Self::Pill => PILL_SIDE,
            Self::Inside(size) => size.inner_button(),
        }
    }

    fn icon(self) -> f32 {
        match self {
            Self::Alone(size) => size.icon(),
            Self::Row => 13.0,
            Self::Tab => TAB_ICON,
            Self::Pill => PILL_ICON,
            Self::Inside(size) => size.icon() - 1.0,
        }
    }
}

/// The colors a button wears.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tones {
    pub muted: Hsla,
    pub foreground: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    /// The fills of a button that is on.
    pub chosen: Shades,
}

/// What a button looks like at rest, under the pointer and pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub text: Hsla,
    pub background: Hsla,
    pub hover_text: Hsla,
    pub hover_background: Hsla,
    pub pressed_background: Hsla,
}

impl Look {
    /// A toggled button is tinted with the accent so it reads as on, and
    /// stays tinted under the pointer. One whose menu is `open` stays as it is
    /// when pressed, which is how a title of a menu bar looks while its menu
    /// is open.
    pub(crate) fn resolve(tones: Tones, toggled: bool, open: bool, disabled: bool) -> Self {
        let clear = Hsla::transparent_black();
        let mut look = if open && !toggled {
            Self {
                text: tones.foreground,
                background: tones.active,
                hover_text: tones.foreground,
                hover_background: tones.active,
                pressed_background: tones.active,
            }
        } else if toggled {
            Self {
                text: tones.foreground,
                background: tones.chosen.rest,
                hover_text: tones.foreground,
                hover_background: tones.chosen.hover,
                pressed_background: tones.chosen.pressed,
            }
        } else {
            Self {
                text: tones.muted,
                background: clear,
                hover_text: tones.foreground,
                hover_background: tones.hover,
                pressed_background: tones.active,
            }
        };
        if disabled {
            look.hover_text = look.text;
            look.hover_background = look.background;
            look.pressed_background = look.background;
        }
        look
    }
}

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A ghost button with an icon, the one every toolbar, field and list row
/// uses. With [`toggled`](Self::toggled) it is a switch, such as a find
/// option.
///
/// ```ignore
/// IconButton::new("find-case", IconName::CaseSensitive)
///     .tooltip("Match Case")
///     .shortcut("Alt+C")
///     .toggled(options.case_sensitive)
///     .inside(FieldSize::Small)
///     .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx)))
/// ```
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    icon: Icon,
    fit: Fit,
    toggled: bool,
    opened: Option<Opened>,
    disabled: bool,
    focusable: bool,
    tooltip: Option<Tip>,
    shortcut: Option<SharedString>,
    on_click: Option<Handler>,
    style: StyleRefinement,
}

impl IconButton {
    /// A button of the medium size.
    pub fn new(id: impl Into<ElementId>, icon: impl Into<Icon>) -> Self {
        Self {
            id: id.into(),
            icon: icon.into(),
            fit: Fit::Alone(FieldSize::Medium),
            toggled: false,
            opened: None,
            disabled: false,
            focusable: false,
            tooltip: None,
            shortcut: None,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    /// As tall as a field of `size`: 24, 28 or 32 px.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.fit = Fit::Alone(size);
        self
    }

    /// The small button of a list row, 20 px.
    #[must_use]
    pub fn row(mut self) -> Self {
        self.fit = Fit::Row;
        self
    }

    /// The smallest button, 16 px, for the close button of a tab.
    #[must_use]
    pub fn tab(mut self) -> Self {
        self.fit = Fit::Tab;
        self
    }

    /// The smallest button, 14 px, for the close button of a pill.
    #[must_use]
    pub fn pill(mut self) -> Self {
        self.fit = Fit::Pill;
        self
    }

    /// Fits inside a field of `size`, clear of its border.
    #[must_use]
    pub fn inside(mut self, size: FieldSize) -> Self {
        self.fit = Fit::Inside(size);
        self
    }

    /// Draws the button as on or off.
    #[must_use]
    pub fn toggled(mut self, toggled: bool) -> Self {
        self.toggled = toggled;
        self
    }

    /// Draws the button pressed while the dropdown that `opened` is shared with has its menu
    /// open, as it is the trigger of that menu.
    #[must_use]
    pub fn opened(mut self, opened: &Opened) -> Self {
        self.opened = Some(opened.clone());
        self
    }

    /// Makes the button the trigger of a dropdown menu: it opens `build`'s menu below it on a
    /// click and stays pressed while the menu is open. `id` names the wrapper that holds the
    /// menu's state, and the result is placed where the button would have been.
    #[must_use]
    pub fn dropdown(
        self,
        id: impl Into<ElementId>,
        build: impl Fn(&mut Window, &mut App) -> Menu + 'static,
    ) -> DropdownMenu<Stateful<Div>> {
        let opened = Opened::default();
        div()
            .id(id)
            .child(self.opened(&opened))
            .dropdown_menu(build)
            .opened(&opened)
    }

    /// Fades the button and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Lets Tab reach the button, which then rings when focused from the
    /// keyboard. Buttons beside a text field leave this off so Tab keeps
    /// moving between fields.
    #[must_use]
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    /// What the button does, shown after a short delay under the pointer.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Tip>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// The shortcut of the action, drawn as key caps in the tooltip, as in
    /// `Ctrl+Shift+H`.
    #[must_use]
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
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

impl Styled for IconButton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The tip of a button: its tooltip with the shortcut drawn as key caps.
pub(super) fn tip_for(tooltip: Option<Tip>, keys: Option<SharedString>) -> Option<Tip> {
    let tip = tooltip?;
    Some(match keys {
        Some(keys) => tip.keys(keys),
        None => tip,
    })
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tone = Tone::of(theme);
        let look = Look::resolve(
            Tones {
                muted: tone.muted,
                foreground: tone.text,
                // Rows and tabs already tint under the pointer, so their
                // buttons step one shade further to stay visible on them.
                hover: if matches!(self.fit, Fit::Row | Fit::Tab | Fit::Pill) {
                    tone.pressed
                } else {
                    tone.hover
                },
                active: tone.pressed,
                chosen: tone.chosen(),
            },
            self.toggled,
            self.opened.as_ref().is_some_and(Opened::get),
            self.disabled,
        );
        let side = crisp(self.fit.side());
        // Buttons inside a field or a row are rounded one step less than
        // what holds them.
        let radius = match self.fit {
            Fit::Alone(_) => theme.radius,
            Fit::Row | Fit::Tab | Fit::Pill | Fit::Inside(_) => {
                (theme.radius - zoomed(2.0)).max(zoomed(2.0))
            }
        };
        let ring = tone.ring;
        let disabled = self.disabled;
        let tip = tip_for(self.tooltip, self.shortcut);
        let button = div()
            .id(self.id.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(side)
            .rounded(radius)
            .border_1()
            .border_color(Hsla::transparent_black())
            .bg(look.background)
            .text_color(look.text)
            .when(disabled, |el| el.opacity(DISABLED_OPACITY))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(look.hover_background).text_color(look.hover_text))
                    .active(move |style| style.bg(look.pressed_background))
            })
            .when(self.focusable && !disabled, |el| {
                el.tab_index(0).focus_ring(ring)
            })
            .child(Icon::new(self.icon).with_size(zoomed(self.fit.icon())));
        let button = match tip {
            Some(tip) => tip::attach(button, &self.id, tip, window, cx),
            None => button,
        };
        button
            .when_some(self.on_click.filter(|_| !disabled), |el, handler| {
                // The row under a row's button must not take its click for its own.
                let in_row = self.fit == Fit::Row;
                el.on_click(move |event, window, cx| {
                    if in_row {
                        cx.stop_propagation();
                    }
                    handler(event, window, cx);
                })
            })
            .refine_style(&self.style)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn tones() -> Tones {
        Tones {
            muted: hsla(0.0, 0.0, 0.6, 1.0),
            foreground: hsla(0.0, 0.0, 0.95, 1.0),
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            active: hsla(0.0, 0.0, 0.3, 1.0),
            chosen: Shades {
                rest: hsla(0.6, 0.8, 0.5, 0.16),
                hover: hsla(0.6, 0.8, 0.5, 0.24),
                pressed: hsla(0.6, 0.8, 0.5, 0.32),
            },
        }
    }

    #[test]
    fn sides_follow_where_the_button_sits() {
        assert!((Fit::Alone(FieldSize::Small).side() - 24.0).abs() < f32::EPSILON);
        assert!((Fit::Alone(FieldSize::Medium).side() - 28.0).abs() < f32::EPSILON);
        assert!((Fit::Row.side() - ROW_SIDE).abs() < f32::EPSILON);
        assert!(Fit::Tab.side() < Fit::Row.side() && Fit::Tab.icon() < Fit::Row.icon());
        assert!(Fit::Pill.side() < Fit::Tab.side() && Fit::Pill.icon() < Fit::Tab.icon());
        assert!(Fit::Inside(FieldSize::Medium).side() < FieldSize::Medium.height());
        assert!(Fit::Inside(FieldSize::Medium).icon() < Fit::Alone(FieldSize::Medium).icon());
    }

    #[test]
    fn a_resting_button_is_muted_and_lights_on_hover() {
        let tones = tones();
        let look = Look::resolve(tones, false, false, false);
        assert_eq!(look.text, tones.muted);
        assert_eq!(look.background, Hsla::transparent_black());
        assert_eq!(look.hover_text, tones.foreground);
        assert_eq!(look.hover_background, tones.hover);
    }

    #[test]
    fn a_toggled_button_is_tinted_with_the_accent() {
        let tones = tones();
        let look = Look::resolve(tones, true, false, false);
        assert_eq!(look.text, tones.foreground);
        assert_eq!(look.background, tones.chosen.rest);
        assert_ne!(look.hover_background, look.background);
    }

    #[test]
    fn a_button_with_an_open_menu_stays_pressed() {
        let tones = tones();
        let look = Look::resolve(tones, false, true, false);
        assert_eq!(look.text, tones.foreground);
        assert_eq!(look.background, tones.active);
        assert_eq!(look.hover_background, look.background);
        // A switch that is on keeps its tint.
        assert_eq!(
            Look::resolve(tones, true, true, false).background,
            tones.chosen.rest
        );
    }

    #[test]
    fn a_tooltip_needs_a_label() {
        assert!(tip_for(None, None).is_none());
        assert!(tip_for(None, Some("Alt+C".into())).is_none());
        assert!(tip_for(Some("Match Case".into()), None).is_some());
        let keyed = tip_for(Some("Match Case".into()), Some("Alt+C".into()));
        assert_eq!(keyed, Some(Tip::new("Match Case").keys("Alt+C")));
    }

    #[test]
    fn a_disabled_button_does_not_react() {
        for toggled in [false, true] {
            let look = Look::resolve(tones(), toggled, false, true);
            assert_eq!(look.hover_text, look.text);
            assert_eq!(look.hover_background, look.background);
            assert_eq!(look.pressed_background, look.background);
        }
    }
}
