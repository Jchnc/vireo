//! An on/off switch.

use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnimationExt as _, App, ElementId, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, Role, SharedString, SpringAnimation,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Toggled, Window, div, px,
};
use std::rc::Rc;

use super::frame::DISABLED_OPACITY;
use super::size::FieldSize;
use crate::focus::FocusRing as _;
use crate::motion::{self, SNAP};
use crate::zoom::zoomed;

type Changed = Rc<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// What a switch is made of, in pixels at a zoom of one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    /// Width of the track.
    width: f32,
    /// Height of the track.
    height: f32,
}

/// Width of the track outline.
const OUTLINE: f32 = 1.0;

/// Space between the outline of the track and the knob.
const GAP: f32 = 2.0;

/// How much the pointer lightens the track, and a press lightens it further.
const HOVER_TINT: f32 = 0.10;
const PRESS_TINT: f32 = 0.18;

impl Geometry {
    const fn of(size: FieldSize) -> Self {
        match size {
            FieldSize::Small => Self {
                width: 28.0,
                height: 16.0,
            },
            FieldSize::Medium => Self {
                width: 34.0,
                height: 20.0,
            },
            FieldSize::Large => Self {
                width: 40.0,
                height: 24.0,
            },
        }
    }

    /// Side of the round knob.
    fn knob(self) -> f32 {
        self.height - 2.0 * (OUTLINE + GAP)
    }

    /// How far the knob moves between off and on.
    fn travel(self) -> f32 {
        self.width - self.height
    }
}

/// The colors a switch wears, with the knob and the track each in both states.
#[derive(Clone, Copy, Debug)]
struct Palette {
    off_track: Hsla,
    off_outline: Hsla,
    off_knob: Hsla,
    on_track: Hsla,
    on_knob: Hsla,
    /// The color over the track that lightens it under the pointer.
    tint: Hsla,
    /// What the ring of the keyboard focus is set off by.
    surface: Hsla,
    ring: Hsla,
}

/// How light an accent may be before a white knob stops standing out from it.
const WHITE_KNOB_LIMIT: f32 = 0.78;

/// The knob of a switch that is on: white, as on every platform, unless the accent is so light
/// that the theme's own text color on it reads better.
fn on_knob(accent: Hsla, text_on_accent: Hsla) -> Hsla {
    if accent.l > WHITE_KNOB_LIMIT {
        text_on_accent
    } else {
        gpui_kit::hsla(0.0, 0.0, 1.0, 1.0)
    }
}

impl Palette {
    fn of(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            // A step off the surface toward the text, so the track reads on any
            // theme, and a firm outline for when the two are close.
            off_track: motion::mix(theme.background, theme.foreground, 0.12),
            off_outline: theme.input,
            off_knob: theme.muted_foreground,
            on_track: theme.primary,
            on_knob: on_knob(theme.primary, theme.primary_foreground),
            tint: theme.foreground,
            surface: theme.background,
            ring: theme.ring,
        }
    }
}

/// An on/off switch with an optional label beside it.
///
/// The knob slides to the side of the state and the track takes its color on the way;
/// both hold still while `workbench.reduce_motion` is on.
///
/// ```ignore
/// Switch::new("word-wrap", self.wrap)
///     .label("Wrap long lines")
///     .on_change(cx.listener(|this, on: &bool, _, cx| this.set_wrap(*on, cx)))
/// ```
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    name: Option<SharedString>,
    size: FieldSize,
    disabled: bool,
    on_change: Option<Changed>,
    style: StyleRefinement,
}

impl Switch {
    /// A switch of the medium size.
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            name: None,
            size: FieldSize::default(),
            disabled: false,
            on_change: None,
            style: StyleRefinement::default(),
        }
    }

    /// The text beside the switch, which also names it to screen readers.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// What screen readers announce when there is no visible label.
    #[must_use]
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The size of the track and of the label.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Fades the switch and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `handler` with the new state when the switch is flipped.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Styled for Switch {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let palette = Palette::of(cx);
        let geometry = Geometry::of(self.size);
        let (checked, disabled) = (self.checked, self.disabled);
        let group: SharedString = format!("switch-{}", self.id).into();
        let toggle = self
            .on_change
            .filter(|_| !disabled)
            .map(|handler| move |window: &mut Window, cx: &mut App| handler(&!checked, window, cx));
        let name = self.name.or_else(|| self.label.clone());

        let track = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .w(zoomed(geometry.width))
            .h(zoomed(geometry.height))
            .rounded_full()
            .border(zoomed(OUTLINE))
            .role(Role::Switch)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .when_some(name, gpui_kit::StatefulInteractiveElement::aria_label)
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .tab_index(0)
                    .focus_halo(palette.ring, palette.surface)
            })
            // The pointer and a press lighten the track by a veil over it, so the
            // colors of the animation underneath are left alone.
            .child(
                div()
                    .id((self.id.clone(), "veil"))
                    .absolute()
                    .size_full()
                    .rounded_full()
                    .when(!disabled, |el| {
                        el.group_hover(group.clone(), move |style| {
                            style.bg(palette.tint.opacity(HOVER_TINT))
                        })
                        .group_active(group.clone(), move |style| {
                            style.bg(palette.tint.opacity(PRESS_TINT))
                        })
                    }),
            )
            .when_some(toggle.clone(), |el, toggle| {
                el.on_click(move |_, window, cx| toggle(window, cx))
            })
            .with_spring(
                (self.id.clone(), "slide"),
                SpringAnimation::new(SNAP).to(f32::from(u8::from(checked))),
                move |track, on| {
                    let knob = div()
                        .absolute()
                        .top(zoomed(GAP))
                        .left(zoomed(GAP + on * geometry.travel()))
                        .size(zoomed(geometry.knob()))
                        .rounded_full()
                        .bg(motion::mix(palette.off_knob, palette.on_knob, on))
                        .shadow_sm();
                    track
                        .bg(motion::mix(palette.off_track, palette.on_track, on))
                        .border_color(motion::mix(palette.off_outline, palette.on_track, on))
                        .child(knob)
                },
            );

        let mut row = div()
            .id((self.id.clone(), "switch"))
            .group(group)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .when(disabled, |el| el.opacity(DISABLED_OPACITY))
            .child(track);
        if let Some(label) = self.label {
            row = row.child(
                div()
                    .id((self.id, "label"))
                    .text_size(zoomed(self.size.text()))
                    .text_color(cx.theme().foreground)
                    .when(!disabled, Styled::cursor_pointer)
                    .child(label)
                    .when_some(toggle, |el, toggle| {
                        el.on_click(move |_, window, cx| toggle(window, cx))
                    }),
            );
        }
        row.refine_style(&self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_knob_fits_inside_the_track_with_room_all_round() {
        for size in [FieldSize::Small, FieldSize::Medium, FieldSize::Large] {
            let geometry = Geometry::of(size);
            assert!(geometry.knob() > 0.0);
            let free = geometry.height - 2.0 * OUTLINE - geometry.knob();
            assert!((free - 2.0 * GAP).abs() < f32::EPSILON);
            // The knob ends with the same room on the side it moves to.
            let end = geometry.width - 2.0 * OUTLINE - GAP - geometry.travel() - geometry.knob();
            assert!((end - GAP).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn the_knob_is_white_except_on_a_very_light_accent() {
        let dark = gpui_kit::hsla(0.0, 0.0, 0.1, 1.0);
        let white = gpui_kit::hsla(0.0, 0.0, 1.0, 1.0);
        assert_eq!(on_knob(gpui_kit::hsla(0.6, 0.8, 0.6, 1.0), dark), white);
        assert_eq!(on_knob(gpui_kit::hsla(0.15, 0.9, 0.9, 1.0), dark), dark);
    }

    #[test]
    fn a_larger_switch_is_wider_and_taller() {
        let small = Geometry::of(FieldSize::Small);
        let large = Geometry::of(FieldSize::Large);
        assert!(small.width < large.width && small.height < large.height);
        assert!(small.travel() < large.travel());
    }
}
