//! A text button.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled, Window, div,
};

use super::frame::DISABLED_OPACITY;

/// How much a button fades while its action runs, which is less than when it cannot be used,
/// as the spinner in it has to be seen.
const BUSY_OPACITY: f32 = 0.85;
use super::size::FieldSize;
use crate::focus::FocusRing as _;
use crate::loading::Spinner;
use crate::tip::{self, Tip};
use crate::zoom::zoomed;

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

/// The colors a button is drawn from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tones {
    pub primary: Hsla,
    pub primary_text: Hsla,
    pub danger: Hsla,
    pub danger_text: Hsla,
    pub input: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub foreground: Hsla,
    pub muted: Hsla,
    pub ring: Hsla,
}

/// How a button looks at rest, under the pointer, pressed and with the
/// keyboard focus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Paint {
    pub background: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub hover_background: Hsla,
    pub pressed_background: Hsla,
    pub focus_ring: Hsla,
}

impl Paint {
    pub(crate) fn resolve(kind: ButtonKind, tones: Tones) -> Self {
        let clear = Hsla::transparent_black();
        match kind {
            ButtonKind::Primary => Self::filled(tones.primary, tones.primary_text),
            ButtonKind::Danger => Self::filled(tones.danger, tones.danger_text),
            ButtonKind::Secondary => Self {
                background: clear,
                border: tones.input,
                text: tones.foreground,
                hover_background: tones.hover,
                pressed_background: tones.active,
                focus_ring: tones.ring,
            },
            ButtonKind::Ghost => Self {
                background: clear,
                border: clear,
                text: tones.muted,
                hover_background: tones.hover,
                pressed_background: tones.active,
                focus_ring: tones.ring,
            },
        }
    }

    /// A button filled with `fill`, which darkens a little under the pointer
    /// and more when pressed. Its focus ring is drawn outside it, in the
    /// fill color.
    fn filled(fill: Hsla, text: Hsla) -> Self {
        Self {
            background: fill,
            border: Hsla::transparent_black(),
            text,
            hover_background: fill.opacity(0.88),
            pressed_background: fill.opacity(0.76),
            focus_ring: fill,
        }
    }

    /// The text color under the pointer: ghost buttons brighten, the rest
    /// keep theirs.
    fn hover_text(self, kind: ButtonKind, foreground: Hsla) -> Hsla {
        if kind == ButtonKind::Ghost {
            foreground
        } else {
            self.text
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
        let paint = Paint::resolve(
            self.kind,
            Tones {
                primary: theme.primary,
                primary_text: theme.primary_foreground,
                danger: theme.danger,
                danger_text: theme.danger_foreground,
                input: theme.input,
                hover: theme.list_hover,
                active: theme.list_active,
                foreground: theme.foreground,
                muted: theme.muted_foreground,
                ring: theme.ring,
            },
        );
        let hover_text = paint.hover_text(self.kind, theme.foreground);
        let inert = self.disabled || self.busy;
        let filled = matches!(self.kind, ButtonKind::Primary | ButtonKind::Danger);
        let surface = theme.background;
        let hover_border = if self.kind == ButtonKind::Secondary {
            theme.muted_foreground.opacity(0.5)
        } else {
            paint.border
        };
        let icon_only = self.label.is_empty() && self.icon.is_some();
        let button = div()
            .id(self.id.clone())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(zoomed(self.size.gap()))
            .h(zoomed(self.size.height()))
            .when(icon_only, |el| el.w(zoomed(self.size.height())))
            .when(!icon_only, |el| el.px(zoomed(self.size.inset() + 4.0)))
            .rounded(theme.radius)
            .border_1()
            .border_color(paint.border)
            .bg(paint.background)
            .text_color(paint.text)
            .text_size(zoomed(self.size.text()))
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .when(self.disabled, |el| el.opacity(DISABLED_OPACITY))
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
                            .border_color(hover_border)
                            .text_color(hover_text)
                    })
                    .active(move |style| style.bg(paint.pressed_background))
                    .when(filled, |el| el.focus_halo(paint.focus_ring, surface))
                    .when(!filled, |el| el.focus_ring(paint.focus_ring))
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

    fn tones() -> Tones {
        Tones {
            primary: hsla(0.6, 0.8, 0.5, 1.0),
            primary_text: hsla(0.0, 0.0, 1.0, 1.0),
            danger: hsla(0.0, 0.8, 0.5, 1.0),
            danger_text: hsla(0.0, 0.0, 1.0, 1.0),
            input: hsla(0.0, 0.0, 0.3, 1.0),
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            active: hsla(0.0, 0.0, 0.25, 1.0),
            foreground: hsla(0.0, 0.0, 0.95, 1.0),
            muted: hsla(0.0, 0.0, 0.6, 1.0),
            ring: hsla(0.6, 0.8, 0.6, 1.0),
        }
    }

    #[test]
    fn filled_kinds_use_their_color_and_darken() {
        let tones = tones();
        let primary = Paint::resolve(ButtonKind::Primary, tones);
        assert_eq!(primary.background, tones.primary);
        assert_eq!(primary.text, tones.primary_text);
        assert_ne!(primary.hover_background, primary.background);
        let danger = Paint::resolve(ButtonKind::Danger, tones);
        assert_eq!(danger.background, tones.danger);
    }

    #[test]
    fn secondary_is_outlined_and_ghost_is_not() {
        let tones = tones();
        let secondary = Paint::resolve(ButtonKind::Secondary, tones);
        assert_eq!(secondary.border, tones.input);
        assert_eq!(secondary.background, Hsla::transparent_black());
        let ghost = Paint::resolve(ButtonKind::Ghost, tones);
        assert_eq!(ghost.border, Hsla::transparent_black());
        assert_eq!(ghost.text, tones.muted);
    }

    #[test]
    fn the_focus_ring_follows_the_kind_of_button() {
        let tones = tones();
        // A plain button rings in the theme's ring color; a filled one wears
        // its own color as a halo outside it, which an inset ring could
        // not show against the fill.
        for kind in [ButtonKind::Secondary, ButtonKind::Ghost] {
            assert_eq!(Paint::resolve(kind, tones).focus_ring, tones.ring);
        }
        assert_eq!(
            Paint::resolve(ButtonKind::Primary, tones).focus_ring,
            tones.primary
        );
        assert_eq!(
            Paint::resolve(ButtonKind::Danger, tones).focus_ring,
            tones.danger
        );
    }

    #[test]
    fn only_ghost_text_changes_under_the_pointer() {
        let tones = tones();
        let ghost = Paint::resolve(ButtonKind::Ghost, tones);
        assert_eq!(
            ghost.hover_text(ButtonKind::Ghost, tones.foreground),
            tones.foreground
        );
        let primary = Paint::resolve(ButtonKind::Primary, tones);
        assert_eq!(
            primary.hover_text(ButtonKind::Primary, tones.foreground),
            primary.text
        );
    }
}
