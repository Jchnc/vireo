//! Rows, tabs and status entries shared by every panel.
//!
//! [`ListRow`] draws the rows of trees, search results, changes, problems and
//! pickers; [`TabItem`] the tabs of the editor, the terminal and the bottom
//! panel; [`StatusItem`] the entries of the status bar and the small
//! toolbars; [`LinkRow`] the actions of the welcome page. They share the
//! sizes of the form controls ([`FieldSize`](crate::form::FieldSize)), the
//! theme's row radius and its hover and selection colors, so a tree, a tab
//! strip and a palette read as one interface.
//!
//! Like the form controls they draw only: the caller keeps the state and
//! decides what a click does. [`ListRow`] and [`TabItem`] are elements, so
//! `on_click`, `on_mouse_down`, `tooltip` and
//! [`context_menu`](crate::menu::ContextMenuExt::context_menu) apply to them
//! as to a `div`.

mod actions;
mod badge;
mod guides;
mod link_row;
mod row;
mod status_item;
mod tab_item;

pub use actions::RowActions;
pub use badge::CountBadge;
pub use guides::{Guides, Scope, TREE_GROUP};
pub use link_row::LinkRow;
pub use row::{Disclosure, ListRow};
pub use status_item::{STATUS_BAR_HEIGHT, StatusItem};
pub use tab_item::{
    COMPACT_RADIUS, HINT_SIZE, PILL_HEIGHT, PILL_MIN_WIDTH, PILL_RADIUS, Pin, ROW_HEIGHT, TabItem,
    TabShape, compact_width, label_size, natural_width, pill_surface,
};

/// Makes a component that wraps a `base: Stateful<Div>` an element callers
/// can chain `on_click`, `on_mouse_down`, `tooltip` and layout calls on.
macro_rules! delegate_element {
    ($name:ident) => {
        impl ::gpui_kit::InteractiveElement for $name {
            fn interactivity(&mut self) -> &mut ::gpui_kit::Interactivity {
                ::gpui_kit::InteractiveElement::interactivity(&mut self.base)
            }
        }

        impl ::gpui_kit::StatefulInteractiveElement for $name {}

        impl ::gpui_kit::Styled for $name {
            fn style(&mut self) -> &mut ::gpui_kit::StyleRefinement {
                ::gpui_kit::Styled::style(&mut self.base)
            }
        }

        impl ::gpui_kit::ParentElement for $name {
            fn extend(&mut self, elements: impl IntoIterator<Item = ::gpui_kit::AnyElement>) {
                ::gpui_kit::ParentElement::extend(&mut self.base, elements);
            }
        }
    };
}

pub(crate) use delegate_element;
