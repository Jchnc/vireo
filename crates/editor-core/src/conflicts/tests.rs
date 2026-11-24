use ropey::Rope;

use super::*;

const TWO_WAY: &str =
    "before\n<<<<<<< HEAD\nours 1\nours 2\n=======\ntheirs\n>>>>>>> feature/x\nafter\n";

const DIFF3: &str =
    "<<<<<<< HEAD\nours\n||||||| merged common ancestors\nbase\n=======\ntheirs\n>>>>>>> feature\n";

/// What `text` becomes when `edits` are applied to it, as the buffer does.
fn applied(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|edit| edit.range.start);
    let mut out = text.to_owned();
    for edit in edits.iter().rev() {
        out.replace_range(edit.range.clone(), &edit.text);
    }
    out
}

fn resolved(text: &str, how: Resolution) -> String {
    let rope = Rope::from_str(text);
    applied(text, resolve_all(&rope, &find_in_rope(&rope), how))
}

#[test]
fn a_two_way_conflict_is_found_with_its_labels_and_sides() {
    let found = find_in_text(TWO_WAY);
    assert_eq!(found.len(), 1);
    let conflict = &found[0];
    assert_eq!(
        (conflict.start, conflict.separator, conflict.end),
        (1, 4, 6)
    );
    assert_eq!(conflict.ancestor, None);
    assert_eq!(conflict.current_label, "HEAD");
    assert_eq!(conflict.incoming_label, "feature/x");
    assert_eq!(conflict.lines(), 1..7);
    assert_eq!(conflict.current(), 2..4);
    assert_eq!(conflict.incoming(), 5..6);
    assert_eq!(conflict.ancestor_lines(), None);
}

#[test]
fn a_diff3_conflict_has_an_ancestor_between_the_sides() {
    let found = find_in_text(DIFF3);
    assert_eq!(found.len(), 1);
    let conflict = &found[0];
    assert_eq!(conflict.ancestor, Some(2));
    assert_eq!(conflict.current(), 1..2);
    assert_eq!(conflict.ancestor_lines(), Some(3..4));
    assert_eq!(conflict.incoming(), 5..6);
    // The ancestor is dropped whichever side is kept.
    assert_eq!(resolved(DIFF3, Resolution::Current), "ours\n");
    assert_eq!(resolved(DIFF3, Resolution::Incoming), "theirs\n");
    assert_eq!(resolved(DIFF3, Resolution::Both), "ours\ntheirs\n");
}

#[test]
fn several_conflicts_are_found_in_order() {
    let text = format!("{TWO_WAY}middle\n{DIFF3}");
    let found = find_in_text(&text);
    assert_eq!(found.len(), 2);
    assert!(found[0].end < found[1].start);
    assert_eq!(found[1].current_label, "HEAD");
}

#[test]
fn text_without_markers_has_no_conflicts() {
    assert_eq!(find_in_text(""), []);
    assert_eq!(find_in_text("fn main() {}\n"), []);
    assert!(!has_start_marker("a = b\n"));
    assert!(has_start_marker(TWO_WAY));
}

#[test]
fn stray_and_nested_looking_markers_are_not_conflicts() {
    // A separator and an end with no start, as in a Markdown heading underline.
    assert_eq!(find_in_text("Title\n=======\ntext\n>>>>>>> x\n"), []);
    // A start never closed.
    assert_eq!(find_in_text("<<<<<<< HEAD\na\n=======\nb\n"), []);
    // An end before any separator.
    assert_eq!(find_in_text("<<<<<<< HEAD\na\n>>>>>>> x\n"), []);
    // Too many or too few characters, or text glued to the marker.
    for line in [
        "<<<<<<<<",
        "<<<<<<",
        "<<<<<<<HEAD",
        "======== ",
        "=======x",
        ">>>>>>>>> x",
    ] {
        let text = format!("<<<<<<< HEAD\na\n=======\nb\n{line}\n");
        assert_eq!(find_in_text(&text), [], "{line:?}");
    }
}

#[test]
fn a_second_start_before_the_end_begins_again() {
    let text =
        "<<<<<<< outer\na\n<<<<<<< inner\nb\n=======\nc\n>>>>>>> x\nd\n=======\ne\n>>>>>>> y\n";
    let found = find_in_text(text);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].start, 2);
    assert_eq!(found[0].current_label, "inner");
    assert_eq!(found[0].incoming_label, "x");
}

#[test]
fn only_the_first_separator_and_ancestor_count() {
    let text = "<<<<<<< a\none\n=======\ntwo\n=======\nthree\n||||||| late\n>>>>>>> b\n";
    let found = find_in_text(text);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].separator, 2);
    assert_eq!(found[0].ancestor, None);
    assert_eq!(found[0].incoming(), 3..7);
}

#[test]
fn markers_inside_strings_and_indented_text_are_ignored() {
    // Written with `concat!` because a trailing `\` would eat the indentation under test.
    let text = concat!(
        "let a = \"<<<<<<< HEAD\";\n",
        "let b = \"=======\";\n",
        "let c = \">>>>>>> x\";\n",
        "    <<<<<<< indented\n",
        "    =======\n",
        "    >>>>>>> indented\n",
        "// <<<<<<< in a comment\n",
    );
    assert_eq!(find_in_text(text), []);
    assert!(has_start_marker(text));
    // A string around a real conflict does not hide it.
    let real = "let s = \"x\";\n<<<<<<< HEAD\nlet s = \"a\";\n=======\nlet s = \"b\";\n>>>>>>> w\n";
    assert_eq!(find_in_text(real).len(), 1);
}

#[test]
fn crlf_line_endings_are_understood_and_kept() {
    let text = "a\r\n<<<<<<< HEAD\r\nours\r\n=======\r\ntheirs\r\n>>>>>>> topic\r\nz\r\n";
    let found = find_in_text(text);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].current_label, "HEAD");
    assert_eq!(found[0].incoming_label, "topic");
    assert_eq!(resolved(text, Resolution::Current), "a\r\nours\r\nz\r\n");
    assert_eq!(resolved(text, Resolution::Incoming), "a\r\ntheirs\r\nz\r\n");
    assert_eq!(
        resolved(text, Resolution::Both),
        "a\r\nours\r\ntheirs\r\nz\r\n"
    );
}

#[test]
fn a_bare_carriage_return_is_not_part_of_a_marker() {
    let text = "<<<<<<< HEAD\r\na\r\n=======\r\nb\r\n>>>>>>> x\r";
    assert_eq!(find_in_text(text).len(), 1);
}

#[test]
fn accepting_a_side_replaces_the_whole_conflict() {
    assert_eq!(
        resolved(TWO_WAY, Resolution::Current),
        "before\nours 1\nours 2\nafter\n"
    );
    assert_eq!(
        resolved(TWO_WAY, Resolution::Incoming),
        "before\ntheirs\nafter\n"
    );
    assert_eq!(
        resolved(TWO_WAY, Resolution::Both),
        "before\nours 1\nours 2\ntheirs\nafter\n"
    );
}

#[test]
fn an_empty_side_resolves_to_nothing() {
    let text = "a\n<<<<<<< HEAD\n=======\nadded\n>>>>>>> x\nb\n";
    assert_eq!(resolved(text, Resolution::Current), "a\nb\n");
    assert_eq!(resolved(text, Resolution::Incoming), "a\nadded\nb\n");
}

#[test]
fn a_conflict_at_the_end_of_text_without_a_line_break_resolves() {
    let text = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> x";
    assert_eq!(resolved(text, Resolution::Current), "ours\n");
    assert_eq!(resolved(text, Resolution::Incoming), "theirs\n");
}

#[test]
fn accepting_all_settles_every_conflict_in_one_set_of_edits() {
    let text = format!("{TWO_WAY}middle\n{DIFF3}tail\n");
    let rope = Rope::from_str(&text);
    let conflicts = find_in_rope(&rope);
    let edits = resolve_all(&rope, &conflicts, Resolution::Incoming);
    assert_eq!(edits.len(), 2);
    assert!(edits[0].range.end <= edits[1].range.start);
    assert_eq!(
        applied(&text, edits),
        "before\ntheirs\nafter\nmiddle\ntheirs\ntail\n"
    );
    assert_eq!(find_in_text(&resolved(&text, Resolution::Current)), []);
}

#[test]
fn a_non_ascii_label_and_body_survive() {
    let text = "<<<<<<< ramé\nñandú ✓\n=======\n日本語\n>>>>>>> 分支\n";
    let found = find_in_text(text);
    assert_eq!(found[0].current_label, "ramé");
    assert_eq!(found[0].incoming_label, "分支");
    assert_eq!(resolved(text, Resolution::Both), "ñandú ✓\n日本語\n");
}

#[test]
fn the_rope_and_the_text_agree() {
    let text = format!("{TWO_WAY}{DIFF3}");
    assert_eq!(find_in_rope(&Rope::from_str(&text)), find_in_text(&text));
}

#[test]
fn a_marker_split_between_chunks_is_still_found() {
    // Wherever the marker falls relative to the chunks of the rope, it is seen.
    for padding in 0..3000 {
        let text = format!("{}<<<<<<< HEAD\nx\n", "a".repeat(padding));
        assert!(rope_has_start_marker(&Rope::from_str(&text)), "{padding}");
        let almost = format!("{}<<<<<< HEAD\nx\n", "a".repeat(padding));
        assert!(
            !rope_has_start_marker(&Rope::from_str(&almost)),
            "{padding}"
        );
    }
    assert!(!rope_has_start_marker(&Rope::new()));
}

#[test]
fn each_accept_is_one_undo_step() {
    use crate::{Buffer, Editor};

    let text = format!("{TWO_WAY}middle\n{DIFF3}");
    let mut editor = Editor::new(Buffer::new(&text));

    // One conflict, then another straight after: two steps, not one.
    let conflicts = find_in_rope(editor.buffer().rope());
    let first = conflicts[0].resolve(editor.buffer().rope(), Resolution::Current);
    assert!(editor.apply_edits(vec![first]));
    let after_first = editor.buffer().rope().to_string();
    let conflicts = find_in_rope(editor.buffer().rope());
    assert_eq!(conflicts.len(), 1);
    let second = conflicts[0].resolve(editor.buffer().rope(), Resolution::Incoming);
    assert!(editor.apply_edits(vec![second]));

    editor.undo();
    assert_eq!(editor.buffer().rope().to_string(), after_first);
    editor.undo();
    assert_eq!(editor.buffer().rope().to_string(), text);
    editor.redo();
    assert_eq!(editor.buffer().rope().to_string(), after_first);

    // Accepting every conflict at once is one step.
    editor.undo();
    let rope = editor.buffer().rope().clone();
    let all = resolve_all(&rope, &find_in_rope(&rope), Resolution::Both);
    assert!(editor.apply_edits(all));
    assert_eq!(find_in_rope(editor.buffer().rope()), []);
    editor.undo();
    assert_eq!(editor.buffer().rope().to_string(), text);
}
