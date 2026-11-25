//! Empty space that makes a file: double-clicking the stretch of a tab strip
//! after its last tab, the welcome page, or an editor group with no tab
//! opens a new Untitled file in that group, as it does in other editors.
//!
//! One click does nothing, so a stray one never leaves a tab behind. What is
//! drawn on the space, such as the rows of the welcome page, takes its own
//! clicks: it stops the space under it from hearing them with
//! `block_mouse_except_scroll`.

use vireo_ui::gpui::{ClickEvent, Context, StatefulInteractiveElement, Window};

use super::Workspace;
use crate::actions::NewFile;
use crate::group::GroupId;

/// Whether a click that is the `click_count`th in a row on empty space opens
/// a file: the second only, so a third in quick succession, which would
/// open another, does not.
pub(crate) fn opens_file(click_count: usize) -> bool {
    click_count == 2
}

impl Workspace {
    /// Opens a new Untitled file in `group`, which takes the focus.
    pub(crate) fn open_untitled_in(
        &mut self,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pointer_focus(group, window, cx);
        self.new_file(&NewFile, window, cx);
    }
}

/// Makes `space`, an element with nothing drawn on it that fills part of
/// `group`, open a new Untitled file in it when double-clicked.
pub(crate) fn open_on_double_click<E: StatefulInteractiveElement>(
    space: E,
    group: GroupId,
    cx: &Context<Workspace>,
) -> E {
    space.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
        if opens_file(event.click_count()) {
            this.open_untitled_in(group, window, cx);
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_second_click_of_a_double_click_opens_a_file() {
        assert!(!opens_file(1), "a single click must not make a tab");
        assert!(opens_file(2));
        assert!(!opens_file(3), "a quick third click does not open another");
        assert!(!opens_file(0));
    }
}
