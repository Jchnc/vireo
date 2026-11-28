//! Fields that hold a secret: a password, a passphrase. They hide what is typed, hand it over in
//! memory that is zeroed when it is dropped, and are emptied once the card or the prompt they
//! belong to is done, so that nothing typed stays in the interface state.

use vireo_ui::gpui::component::input::InputState;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, SharedString, Window};
use zeroize::Zeroizing;

/// A hidden field that shows `placeholder` while it is empty.
pub(crate) fn new<T: 'static>(
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    let placeholder = placeholder.into();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(true)
    })
}

/// What is typed in `input`, copied once into memory that is zeroed when dropped. The text is
/// read from the field's own storage, so no other copy is made on the way.
pub(crate) fn typed(input: &Entity<InputState>, cx: &App) -> Zeroizing<String> {
    let text = input.read(cx).text();
    let mut secret = Zeroizing::new(String::with_capacity(text.len()));
    for chunk in text.chunks() {
        secret.push_str(chunk);
    }
    secret
}

/// [`typed`], or nothing when the field is empty.
pub(crate) fn typed_or_none(input: &Entity<InputState>, cx: &App) -> Option<Zeroizing<String>> {
    Some(typed(input, cx)).filter(|secret| !secret.is_empty())
}

/// Empties the fields, together with what they remember to undo.
pub(crate) fn wipe(inputs: &[&Entity<InputState>], window: &mut Window, cx: &mut App) {
    for input in inputs {
        input.update(cx, |state, cx| state.set_value("", window, cx));
    }
}
