//! What the page tells the interface about itself, besides what a panel posts.
//!
//! The interface draws the page, so it has no window of it to ask how the pointer should look or
//! what is selected: a script in every page ([`SCRIPT`]) answers, with the messages read here.

use crate::engine::{Cursor, Event};

/// The script that runs in every document, and posts to the message handler [`HANDLER`].
pub(super) const SCRIPT: &str = include_str!("helper.js");

/// The name of the message handler the script posts to.
pub(super) const HANDLER: &std::ffi::CStr = c"vireoview";

/// The event a message of the script stands for, if it is one.
pub(super) fn event_of(json: &str) -> Option<Event> {
    let message: serde_json::Value = serde_json::from_str(json).ok()?;
    let value = message.get("value")?.as_str()?;
    match message.get("kind")?.as_str()? {
        "cursor" => Some(Event::Cursor(cursor_of(value))),
        "copied" => Some(Event::Copied(value.to_owned())),
        _ => None,
    }
}

/// The cursor a style of CSS asks for. Those the interface has no better for are the closest it
/// has; a cursor that is not known is the arrow.
fn cursor_of(style: &str) -> Cursor {
    match style {
        "pointer" => Cursor::Pointer,
        "text" | "vertical-text" => Cursor::Text,
        "crosshair" | "cell" => Cursor::Crosshair,
        "grab" => Cursor::Grab,
        "grabbing" => Cursor::Grabbing,
        "wait" | "progress" => Cursor::Wait,
        "not-allowed" | "no-drop" => Cursor::NotAllowed,
        "col-resize" | "e-resize" | "w-resize" | "ew-resize" => Cursor::ColResize,
        "row-resize" | "n-resize" | "s-resize" | "ns-resize" => Cursor::RowResize,
        "move" | "all-scroll" => Cursor::Move,
        "none" => Cursor::None,
        _ => Cursor::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_message_is_the_cursor_of_its_style() {
        let event = event_of(r#"{"kind":"cursor","value":"pointer"}"#);
        assert!(matches!(event, Some(Event::Cursor(Cursor::Pointer))));
        let event = event_of(r#"{"kind":"cursor","value":"ew-resize"}"#);
        assert!(matches!(event, Some(Event::Cursor(Cursor::ColResize))));
    }

    #[test]
    fn a_style_that_is_not_known_is_the_arrow() {
        assert_eq!(cursor_of("zoom-in"), Cursor::Default);
        assert_eq!(cursor_of(""), Cursor::Default);
    }

    #[test]
    fn a_copy_message_carries_the_text() {
        let event = event_of(r#"{"kind":"copied","value":"two\nlines"}"#);
        assert!(matches!(event, Some(Event::Copied(text)) if text == "two\nlines"));
    }

    #[test]
    fn what_is_not_a_message_of_the_script_is_nothing() {
        assert!(event_of("not json").is_none());
        assert!(event_of(r#"{"kind":"other","value":"x"}"#).is_none());
        assert!(event_of(r#"{"kind":"cursor"}"#).is_none());
    }
}
