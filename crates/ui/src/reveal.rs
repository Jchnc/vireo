//! A body that opens and closes by growing and shrinking, for a section that is folded away.
//!
//! The height is a spring, so a body that is pointed at again while it moves turns round from
//! where it is instead of starting over. A body that is mounted already open, or already
//! shut, is drawn so, without moving. Both hold still while `workbench.reduce_motion` is on.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnimationExt as _, AnyElement, App, ElementId, IntoElement, ParentElement, RenderOnce,
    SpringAnimation, Styled as _, Window, div,
};

use crate::motion::SNAP;
use crate::zoom::zoomed;

/// What a section holds, shown at `height` when open and not drawn at all once it is shut.
///
/// The height has to be given, as the body is cut to the part of it that is open at the
/// moment:
///
/// ```ignore
/// Reveal::new("more", expanded, rows.len() as f32 * ROW_HEIGHT).children(rows)
/// ```
#[derive(IntoElement)]
pub struct Reveal {
    id: ElementId,
    open: bool,
    height: f32,
    children: Vec<AnyElement>,
}

impl Reveal {
    /// A body of `height` pixels, at zoom 1, that is open or shut; `id` must be unique among
    /// the elements of a window.
    pub fn new(id: impl Into<ElementId>, open: bool, height: f32) -> Self {
        Self {
            id: id.into(),
            open,
            height,
            children: Vec::new(),
        }
    }
}

impl ParentElement for Reveal {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Reveal {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (height, children) = (self.height, self.children);
        div().overflow_hidden().with_spring(
            self.id,
            SpringAnimation::new(SNAP).to(f32::from(u8::from(self.open))),
            move |body, share| {
                // The spring can overshoot a little, which the body must not.
                let share = share.clamp(0.0, 1.0);
                body.h(zoomed(height * share))
                    .when(share > 0.0, |body| body.children(children))
            },
        )
    }
}
