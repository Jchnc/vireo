//! Text that quotes code between backticks, as the messages of compilers and language servers do
//! (expected "`i32`, found `&str`"): the quoted parts are drawn in the code font on the surface
//! of code blocks, without their backticks.

use std::rc::Rc;

use vireo_ui::SelectableText;
use vireo_ui::gpui::{AnyElement, Hsla, IntoElement as _, SharedString, TextRun, font};

use super::Ctx;

/// A stretch of a message: how many bytes of the shown text it spans, and whether it is code.
type Run = (usize, bool);

/// `message` without the backticks around its code, and the runs that tell the code from the
/// rest. A backtick with no partner stays as it is.
fn split(message: &str) -> (String, Vec<Run>) {
    let mut text = String::with_capacity(message.len());
    let mut runs = Vec::new();
    let mut rest = message;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('`') else {
            break;
        };
        push(&mut text, &mut runs, &rest[..open], false);
        push(&mut text, &mut runs, &after[..close], true);
        rest = &after[close + 1..];
    }
    push(&mut text, &mut runs, rest, false);
    (text, runs)
}

/// Appends `part` to `text` as a run of its own, unless it is empty.
fn push(text: &mut String, runs: &mut Vec<Run>, part: &str, code: bool) {
    if !part.is_empty() {
        text.push_str(part);
        runs.push((part.len(), code));
    }
}

/// Selectable text in the interface font and color `fill`, with what is quoted in backticks in
/// the code font.
pub(crate) fn text(message: &str, ctx: &Ctx, id: &str, fill: Hsla) -> AnyElement {
    let (text, runs) = split(message);
    let (ui, mono) = (font(ctx.ui_font.clone()), font(ctx.mono_font.clone()));
    let runs = runs
        .into_iter()
        .map(|(len, code)| TextRun {
            len,
            font: if code { mono.clone() } else { ui.clone() },
            color: fill,
            background_color: code.then_some(ctx.code_background),
            underline: None,
            strikethrough: None,
        })
        .collect();
    SelectableText::new(
        SharedString::from(id.to_owned()),
        ctx.next_order(),
        SharedString::from(text),
        runs,
        Vec::new(),
        Rc::clone(&ctx.on_link),
        ctx.selection,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_in_backticks_is_drawn_without_them() {
        let (text, runs) = split("expected `i32`, found `&str`");
        assert_eq!(text, "expected i32, found &str");
        assert_eq!(
            runs,
            [(9, false), (3, true), (8, false), (4, true)],
            "`expected `, `i32`, `, found ` and `&str`"
        );
        assert_eq!(runs.iter().map(|(len, _)| len).sum::<usize>(), text.len());
    }

    #[test]
    fn a_message_without_code_is_one_run() {
        assert_eq!(
            split("unused variable"),
            ("unused variable".into(), vec![(15, false)])
        );
        assert_eq!(split(""), (String::new(), Vec::new()));
    }

    #[test]
    fn a_backtick_without_a_partner_stays() {
        let (text, runs) = split("`a` and `b");
        assert_eq!(text, "a and `b");
        assert_eq!(runs, [(1, true), (7, false)]);
        let (text, runs) = split("one ` only");
        assert_eq!(text, "one ` only");
        assert_eq!(runs, [(10, false)]);
    }

    #[test]
    fn empty_quotes_leave_no_run() {
        let (text, runs) = split("a `` b");
        assert_eq!(text, "a  b");
        assert_eq!(runs, [(2, false), (2, false)]);
    }
}
