//! A text field for searching.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::InputState;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, IntoElement, Pixels, RenderOnce, SharedString,
    StyleRefinement, Styled, Window,
};

use super::icon_button::IconButton;
use super::size::FieldSize;
use super::text_field::TextField;

/// A [`TextField`] for searching: a magnifier before the text, a button that
/// clears it, and after it the option toggles of the search, such as case,
/// whole word and regular expression.
///
/// ```ignore
/// SearchField::new("find", &self.query)
///     .size(FieldSize::Small)
///     .clearable(false)
///     .toggle(IconButton::new("find-case", IconName::CaseSensitive)
///         .tooltip("Match Case")
///         .shortcut("Alt+C")
///         .toggled(self.case)
///         .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx))))
/// ```
#[derive(IntoElement)]
pub struct SearchField {
    id: ElementId,
    input: Entity<InputState>,
    field: TextField,
    size: FieldSize,
    icon: bool,
    clearable: bool,
    toggles: Vec<IconButton>,
    extra: Vec<AnyElement>,
}

impl SearchField {
    /// A field of the medium size; `id` must be unique in the window.
    pub fn new(id: impl Into<ElementId>, input: &Entity<InputState>) -> Self {
        let id = id.into();
        Self {
            field: TextField::new(id.clone(), input),
            id,
            input: input.clone(),
            size: FieldSize::default(),
            icon: true,
            clearable: true,
            toggles: Vec::new(),
            extra: Vec::new(),
        }
    }

    /// The height, text size and spacing of the field.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self.field = self.field.size(size);
        self
    }

    /// Whether the magnifier is drawn; on by default.
    #[must_use]
    pub fn icon(mut self, icon: bool) -> Self {
        self.icon = icon;
        self
    }

    /// Whether a button clears the text while there is some; on by default.
    #[must_use]
    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    /// Adds an option toggle after the text. It is fitted to the field, so
    /// it need not be sized.
    #[must_use]
    pub fn toggle(mut self, toggle: IconButton) -> Self {
        self.toggles.push(toggle);
        self
    }

    /// Turns the border red, as when the query is not a valid pattern.
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.field = self.field.invalid(invalid);
        self
    }

    /// Fades the field and stops it taking input.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.field = self.field.disabled(disabled);
        self
    }

    /// Leaves out the border and background, for a field on a surface of its
    /// own such as a palette.
    #[must_use]
    pub fn bare(mut self, bare: bool) -> Self {
        self.field = self.field.bare(bare);
        self
    }

    /// Sets the text size when the size's own does not fit.
    #[must_use]
    pub fn text_size(mut self, size: impl Into<Pixels>) -> Self {
        self.field = self.field.text_size(size);
        self
    }

    /// Adds an element after the toggles.
    #[must_use]
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.extra.push(element.into_any_element());
        self
    }
}

impl Styled for SearchField {
    fn style(&mut self) -> &mut StyleRefinement {
        self.field.style()
    }
}

impl RenderOnce for SearchField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.size;
        let mut field = self.field;
        if self.icon {
            field = field.leading(Icon::new(IconName::Search));
        }
        if self.clearable && !self.input.read(cx).value().is_empty() {
            let input = self.input;
            field = field.trailing(
                IconButton::new((self.id, "clear"), IconName::X)
                    .inside(size)
                    .tooltip(SharedString::from("Clear"))
                    .on_click(move |_, window, cx| {
                        input.update(cx, |state, cx| {
                            state.clean(window, cx);
                            state.focus(window, cx);
                        });
                    }),
            );
        }
        for toggle in self.toggles {
            field = field.trailing(toggle.inside(size));
        }
        for element in self.extra {
            field = field.trailing(element);
        }
        field
    }
}
