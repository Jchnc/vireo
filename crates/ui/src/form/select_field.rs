//! A dropdown.

use gpui_kit::assets::IconName;
use gpui_kit::component::searchable_list::{SearchableListDelegate, SearchableListItem};
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{Icon, Sizable as _, Size, StyledExt as _};
use gpui_kit::{
    App, ElementId, Entity, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

use super::frame::FieldFrame;
use super::size::FieldSize;
use crate::zoom::zoomed;

/// A dropdown in the shared frame. The choices and the selection live in the
/// caller's [`SelectState`], whose events report what was picked.
///
/// ```ignore
/// SelectField::new("theme", "Theme", &self.themes).placeholder("Choose a theme")
/// ```
#[derive(IntoElement)]
pub struct SelectField<D: SearchableListDelegate + 'static>
where
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    id: ElementId,
    state: Entity<SelectState<D>>,
    label: SharedString,
    placeholder: Option<SharedString>,
    size: FieldSize,
    invalid: bool,
    disabled: bool,
    style: StyleRefinement,
}

impl<D> SelectField<D>
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    /// A dropdown of the medium size. `label` is what screen readers
    /// announce.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        state: &Entity<SelectState<D>>,
    ) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            label: label.into(),
            placeholder: None,
            size: FieldSize::default(),
            invalid: false,
            disabled: false,
            style: StyleRefinement::default(),
        }
    }

    /// What shows while nothing is selected.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// The height and text size of the dropdown.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Turns the border red.
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Fades the dropdown and stops it opening.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<D> Styled for SelectField<D>
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl<D> RenderOnce for SelectField<D>
where
    D: SearchableListDelegate + 'static,
    <D::Item as SearchableListItem>::Value: PartialEq + Clone,
{
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut select = Select::new(&self.state)
            .with_size(Size::Small)
            .appearance(false)
            .disabled(self.disabled)
            .accessibility_label(self.label)
            .icon(Icon::new(IconName::ChevronDown))
            .h_full()
            .text_size(zoomed(self.size.text()));
        if let Some(placeholder) = self.placeholder {
            select = select.placeholder(placeholder);
        }
        FieldFrame::new(self.id)
            .size(self.size)
            .invalid(self.invalid)
            .disabled(self.disabled)
            .refine_style(&self.style)
            .child(select)
    }
}
