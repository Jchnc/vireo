//! Items of popup menus that act on the view that opened them.

use vireo_ui::gpui::component::h_flex;
use vireo_ui::gpui::component::menu::PopupMenuItem;
use vireo_ui::gpui::{Context, ParentElement as _, Styled as _, WeakEntity, Window};

/// A menu item that runs `run` on `view`, if it still exists.
pub(crate) fn menu_item<T: 'static>(
    view: &WeakEntity<T>,
    label: &'static str,
    run: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| run(this, window, cx));
    })
}

/// A menu item with its shortcut drawn as key caps at the right.
pub(crate) fn keyed_menu_item<T: 'static>(
    view: &WeakEntity<T>,
    label: &'static str,
    keys: &'static str,
    run: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::element(move |_, _| {
        h_flex()
            .w_full()
            .gap_6()
            .justify_between()
            .child(label)
            .child(vireo_ui::Shortcut::new(keys).small())
    })
    .on_click(move |_, window, cx| {
        let _ = view.update(cx, |this, cx| run(this, window, cx));
    })
}
