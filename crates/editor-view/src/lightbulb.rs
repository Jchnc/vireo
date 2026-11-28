//! The lightbulb in the gutter: a small bulb beside the line of the cursor when there is
//! something to do there, which a click turns into the list of code actions.
//!
//! The view knows only what to draw. Whether there is anything to do belongs to the window
//! around it, which asks the language server once the cursor has rested and answers with
//! [`EditorView::set_lightbulb`]. The bulb is for the line it was given: it is not drawn when the
//! cursor is on another, and what is typed on the line leaves it as it is until the answer to the
//! next question comes, so that it does not blink with every key.

use vireo_ui::gpui::{Bounds, Context, Pixels, Point};

use crate::view::EditorView;

/// What the lightbulb says there is, which its color shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightbulbKind {
    /// A fix for a problem, or the action the server prefers.
    Fix,
    /// Only changes of the code, such as a refactoring.
    Refactor,
}

/// What the view keeps about the lightbulb.
#[derive(Default)]
pub(crate) struct Lightbulb {
    /// The line the bulb was given for, and what it says.
    shown: Option<(usize, LightbulbKind)>,
    /// Where the bulb was drawn last frame.
    pub hit: Option<Bounds<Pixels>>,
    /// Whether the pointer is over it, which lights it.
    pub hovered: bool,
}

impl EditorView {
    /// Shows the lightbulb on `hint`'s line, or takes it away; the bulb is drawn while the cursor
    /// is on that line.
    pub fn set_lightbulb(&mut self, hint: Option<(usize, LightbulbKind)>, cx: &mut Context<Self>) {
        if self.lightbulb.shown != hint {
            self.lightbulb.shown = hint;
            cx.notify();
        }
    }

    /// The line the lightbulb is drawn on and what it says: the line of the cursor, when the
    /// bulb was given for it and the setting allows one.
    pub(crate) fn current_lightbulb(&self) -> Option<(usize, LightbulbKind)> {
        self.lightbulb
            .shown
            .filter(|(line, _)| self.appearance.lightbulb && *line == self.newest_row())
    }

    /// Whether the lightbulb is at `position`.
    pub(crate) fn lightbulb_hit(&self, position: Point<Pixels>) -> bool {
        self.lightbulb
            .hit
            .is_some_and(|bounds| bounds.contains(&position))
    }

    /// Remembers whether the pointer is over the lightbulb, to light it.
    pub(crate) fn track_lightbulb_hover(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let over = self.lightbulb_hit(position);
        if over != self.lightbulb.hovered {
            self.lightbulb.hovered = over;
            cx.notify();
        }
    }
}
