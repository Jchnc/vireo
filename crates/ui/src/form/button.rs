//! A text button.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Window, div,
};

use super::size::FieldSize;
use super::tone::{BUSY_OPACITY, DISABLED_OPACITY, Tone};
use crate::focus::FocusRing as _;
use crate::loading::Spinner;
use crate::tip::{self, Tip};
use crate::zoom::{crisp, zoomed};

/// What a button means, which decides how it is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one thing to do here, filled with the accent.
    Primary,
    /// An ordinary action, outlined like a field.
    #[default]
    Secondary,
    /// A quiet action that only shows its text.
    Ghost,
    /// An action that destroys something, filled with the error color.
    Danger,
}

/// How a button looks at rest, under the pointer, pressed and with the
/// keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Paint {
    pub background: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub hover_background: Hsla,
    pub hover_border: Hsla,
    pub hover_text: Hsla,
    pub pressed_background: Hsla,
    pub focus_ring: Hsla,
}

impl Paint {
    /// The look of a `kind` of button. One that cannot be used keeps its shape and does not
    /// react to the pointer: a filled one goes neutral, the others only fade, which the caller
    /// does.
    pub(crate) fn resolve(kind: ButtonKind, tone: Tone, disabled: bool) -> Self {
        let clear = Hsla::transparent_black();
        let paint = match kind {
            ButtonKind::Primary => Self::filled(tone.accent, tone.accent_text),
            ButtonKind::Danger => Self::filled(tone.danger, tone.danger_text),
            ButtonKind::Secondary => Self {
                background: clear,
                border: tone.edge,
                text: tone.text,
                hover_background: tone.hover,
                hover_border: tone.edge_hover(),
                hover_text: tone.text,
                pressed_background: tone.pressed,
                focus_ring: tone.ring,
            },
            ButtonKind::Ghost => Self {
                background: clear,
                border: clear,
                text: tone.muted,
                hover_background: tone.hover,
                hover_border: clear,
                hover_text: tone.text,
                pressed_background: tone.pressed,
                focus_ring: tone.ring,
            },
        };
        if !disabled {
            return paint;
        }
        let filled = matches!(kind, ButtonKind::Primary | ButtonKind::Danger);
        let background = if filled {
            tone.inert_fill()
        } else {
            paint.background
        };
        Self {
            background,
            text: if filled { tone.muted } else { paint.text },
            hover_background: background,
            hover_border: paint.border,
            hover_text: if filled { tone.muted } else { paint.text },
            pressed_background: background,
            ..paint
        }
    }

    /// A button filled with `fill`, which darkens a step under the pointer and one more when
    /// pressed. Its focus ring is drawn outside it, in the fill color.
    fn filled(fill: Hsla, text: Hsla) -> Self {
        let shades = Tone::solid(fill);
        Self {
            background: shades.rest,
            border: Hsla::transparent_black(),
            text,
            hover_background: shades.hover,
            hover_border: Hsla::transparent_black(),
            hover_text: text,
            pressed_background: shades.pressed,
            focus_ring: fill,
        }
    }
}

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A button with a text label, and an icon before it when wanted. With an empty label it is a
/// square button that shows only its icon, which should then say what it does in its tooltip.
///
/// ```ignore
/// Button::new("commit", "Commit")
///     .kind(ButtonKind::Primary)
///     .full_width()
///     .on_click(cx.listener(|this, _, window, cx| this.commit(window, cx)))
/// ```
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    kind: ButtonKind,
    size: FieldSize,
    disabled: bool,
    busy: bool,
    focus: Option<FocusHandle>,
    focus_shown: bool,
    tooltip: Option<Tip>,
    on_click: Option<Handler>,
    style: StyleRefinement,
}

impl Button {
    /// A secondary button of the medium size.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            kind: ButtonKind::default(),
            size: FieldSize::default(),
            disabled: false,
            busy: false,
            focus: None,
            focus_shown: false,
            tooltip: None,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    /// Which look the button has.
    #[must_use]
    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The height of the button: 24, 28 or 32 px.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Makes the button as wide as what holds it.
    #[must_use]
    pub fn full_width(self) -> Self {
        self.w_full()
    }

    /// Fades the button and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows that the action is running: a spinner takes the place of the icon and
    /// the button ignores clicks, so it cannot be started twice.
    #[must_use]
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// Lets the caller tell whether the button has the focus, or give it
    /// the focus, through `handle`. Tab reaches the button only if the
    /// handle is a tab stop, see `FocusHandle::tab_stop`.
    #[must_use]
    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    /// Draws the focus ring whenever the button has the focus, not only after a key was pressed:
    /// for the default button of a dialog, which has the focus when the dialog opens, from a
    /// click or not, and should show it. Needs a [`focus_handle`](Self::focus_handle).
    #[must_use]
    pub fn focus_shown(mut self, shown: bool) -> Self {
        self.focus_shown = shown;
        self
    }

    /// What the button does when its label does not say enough, shown after
    /// a short delay under the pointer.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Tip>) -> Self {
        self.tooltip = Some(tooltip.into());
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

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tone = Tone::of(theme);
        let paint = Paint::resolve(self.kind, tone, self.disabled);
        let inert = self.disabled || self.busy;
        let filled = matches!(self.kind, ButtonKind::Primary | ButtonKind::Danger);
        let surface = tone.surface;
        let icon_only = self.label.is_empty() && self.icon.is_some();
        let button = div()
            .id(self.id.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(zoomed(self.size.gap()))
            .h(crisp(self.size.height()))
            .when(icon_only, |el| el.w(crisp(self.size.height())))
            .when(!icon_only, |el| el.px(zoomed(self.size.inset() + 4.0)))
            .rounded(theme.radius)
            .border_1()
            .border_color(paint.border)
            .bg(paint.background)
            .text_color(paint.text)
            .text_size(zoomed(self.size.text()))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .when(self.disabled && !filled, |el| el.opacity(DISABLED_OPACITY))
            .when(self.busy, |el| el.opacity(BUSY_OPACITY))
            .when_some(self.focus.filter(|_| !inert), |el, handle| {
                el.track_focus(&handle)
            })
            .when(!inert, |el| {
                el.cursor_pointer()
                    .tab_index(0)
                    .hover(move |style| {
                        style
                            .bg(paint.hover_background)
                            .border_color(paint.hover_border)
                            .text_color(paint.hover_text)
                    })
                    .active(move |style| style.bg(paint.pressed_background))
                    .when(filled, |el| el.focus_halo(paint.focus_ring, surface))
                    .when(!filled, |el| el.focus_ring(paint.focus_ring))
                    .when(self.focus_shown && filled, |el| {
                        el.focused_halo(paint.focus_ring, surface)
                    })
                    .when(self.focus_shown && !filled, |el| {
                        el.focused_ring(paint.focus_ring)
                    })
            })
            // A spinner takes the place of the icon, or the front of the label when there is none.
            .when(self.busy, |el| el.child(Spinner::new().size(self.size.icon() - 1.0).color(paint.text)))
            .when(!self.busy, |el| {
                el.children(
                    self.icon
                        .map(|icon| icon.with_size(zoomed(self.size.icon() - 1.0))),
                )
            })
            .when(!icon_only, |el| el.child(self.label.clone()));
        // A tip that only says what the label already does is noise.
        let button = match self.tooltip.filter(|tip| !tip.repeats(&self.label)) {
            Some(tip) => tip::attach(button, &self.id, tip, window, cx),
            None => button,
        };
        button
            .when_some(self.on_click.filter(|_| !inert), |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .refine_style(&self.style)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn tone() -> Tone {
        Tone {
            surface: hsla(0.0, 0.0, 0.1, 1.0),
            text: hsla(0.0, 0.0, 0.95, 1.0),
            muted: hsla(0.0, 0.0, 0.6, 1.0),
            edge: hsla(0.0, 0.0, 0.3, 1.0),
            ring: hsla(0.6, 0.8, 0.6, 1.0),
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            pressed: hsla(0.0, 0.0, 0.25, 1.0),
            accent: hsla(0.6, 0.8, 0.5, 1.0),
            accent_text: hsla(0.0, 0.0, 1.0, 1.0),
            danger: hsla(0.0, 0.8, 0.5, 1.0),
            danger_text: hsla(0.0, 0.0, 1.0, 1.0),
        }
    }

    #[test]
    fn filled_kinds_use_their_color_and_darken() {
        let tone = tone();
        let primary = Paint::resolve(ButtonKind::Primary, tone, false);
        assert_eq!(primary.background, tone.accent);
        assert_eq!(primary.text, tone.accent_text);
        assert!(primary.hover_background.l < primary.background.l);
        assert!(primary.pressed_background.l < primary.hover_background.l);
        let danger = Paint::resolve(ButtonKind::Danger, tone, false);
        assert_eq!(danger.background, tone.danger);
    }

    #[test]
    fn secondary_is_outlined_and_ghost_is_not() {
        let tone = tone();
        let secondary = Paint::resolve(ButtonKind::Secondary, tone, false);
        assert_eq!(secondary.border, tone.edge);
        assert_eq!(secondary.hover_border, tone.edge_hover());
        assert_eq!(secondary.background, Hsla::transparent_black());
        let ghost = Paint::resolve(ButtonKind::Ghost, tone, false);
        assert_eq!(ghost.border, Hsla::transparent_black());
        assert_eq!(ghost.text, tone.muted);
    }

    #[test]
    fn the_focus_ring_follows_the_kind_of_button() {
        let tone = tone();
        // A plain button rings in the theme's ring color; a filled one wears
        // its own color as a halo outside it, which an inset ring could
        // not show against the fill.
        for kind in [ButtonKind::Secondary, ButtonKind::Ghost] {
            assert_eq!(Paint::resolve(kind, tone, false).focus_ring, tone.ring);
        }
        assert_eq!(
            Paint::resolve(ButtonKind::Primary, tone, false).focus_ring,
            tone.accent
        );
        assert_eq!(
            Paint::resolve(ButtonKind::Danger, tone, false).focus_ring,
            tone.danger
        );
    }

    #[test]
    fn only_ghost_text_changes_under_the_pointer() {
        let tone = tone();
        let ghost = Paint::resolve(ButtonKind::Ghost, tone, false);
        assert_eq!(ghost.hover_text, tone.text);
        assert_ne!(ghost.hover_text, ghost.text);
        let primary = Paint::resolve(ButtonKind::Primary, tone, false);
        assert_eq!(primary.hover_text, primary.text);
    }

    #[test]
    fn a_filled_button_that_cannot_be_used_goes_neutral_and_holds_still() {
        let tone = tone();
        let paint = Paint::resolve(ButtonKind::Primary, tone, true);
        assert_eq!(paint.background, tone.inert_fill());
        assert_eq!(paint.text, tone.muted);
        assert_eq!(paint.hover_background, paint.background);
        assert_eq!(paint.pressed_background, paint.background);
        let outlined = Paint::resolve(ButtonKind::Secondary, tone, true);
        assert_eq!(outlined.hover_border, outlined.border);
    }
}
