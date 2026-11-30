use vireo_editor_core::{Buffer, Edit};

use super::*;

/// A text with two conflicts, on lines 1..=5 and 8..=14.
const TEXT: &str = "head\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> topic\nmiddle\nmore\n<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n>>>>>>> topic\ntail\n";

fn blocks() -> Vec<Conflict> {
    conflicts::find_in_text(TEXT)
}

#[test]
fn a_text_with_markers_is_read_and_one_without_is_not() {
    assert_eq!(find(&Buffer::new(TEXT)).len(), 2);
    assert_eq!(find(&Buffer::new("fn main() {}\n")), []);
}

#[test]
fn a_text_too_long_to_read_has_no_conflicts_found() {
    let long = format!("{TEXT}{}", "x".repeat(MAX_SCANNED_BYTES));
    assert_eq!(find(&Buffer::new(&long)), []);
}

#[test]
fn the_conflict_at_a_line_includes_its_markers() {
    let blocks = blocks();
    assert_eq!(conflict_at(&blocks, 0), None);
    assert_eq!(conflict_at(&blocks, 1), Some(0));
    assert_eq!(conflict_at(&blocks, 3), Some(0));
    assert_eq!(conflict_at(&blocks, 5), Some(0));
    assert_eq!(conflict_at(&blocks, 6), None);
    assert_eq!(conflict_at(&blocks, 10), Some(1));
    assert_eq!(conflict_at(&blocks, 99), None);
    assert_eq!(conflict_at(&[], 1), None);
}

#[test]
fn moving_between_conflicts_wraps_around_the_text() {
    let blocks = blocks();
    let starts: Vec<usize> = blocks.iter().map(|block| block.start).collect();
    assert_eq!(starts, [1, 8]);
    assert_eq!(step(&blocks, 0, true), Some(0));
    assert_eq!(step(&blocks, 1, true), Some(1));
    assert_eq!(step(&blocks, 8, true), Some(0));
    assert_eq!(step(&blocks, 12, false), Some(1));
    assert_eq!(step(&blocks, 8, false), Some(0));
    assert_eq!(step(&blocks, 1, false), Some(1));
    assert_eq!(step(&[], 3, true), None);
    assert_eq!(step(&[], 3, false), None);
}

#[test]
fn only_the_opening_line_of_a_conflict_holds_the_links() {
    let blocks = blocks();
    for row in [1, 8] {
        assert!(opens_conflict(&blocks, row), "{row}");
    }
    for row in [0, 2, 3, 5, 9, 10, 14, 15] {
        assert!(!opens_conflict(&blocks, row), "{row}");
    }
    assert!(!opens_conflict(&[], 1));
}

#[test]
fn marker_lines_are_told_from_the_lines_between_them() {
    let blocks = blocks();
    for row in [1, 3, 5, 8, 10, 12, 14] {
        assert!(is_marker_line(&blocks, row), "{row}");
    }
    for row in [0, 2, 4, 6, 7, 9, 11, 13, 15] {
        assert!(!is_marker_line(&blocks, row), "{row}");
    }
}

/// The changes an edit of `buffer` makes, found the way the view finds them.
fn changes_of(buffer: &mut Buffer, edit: Edit) -> Vec<TextChange> {
    let before = buffer.version();
    buffer.edit([edit]).expect("edit");
    buffer.changes_since(before).expect("recent")
}

#[test]
fn typing_inside_a_side_does_not_read_the_text_again() {
    let mut buffer = Buffer::new(TEXT);
    let blocks = blocks();
    let at = buffer.point_to_offset(Point { row: 2, column: 2 });
    let changes = changes_of(
        &mut buffer,
        Edit {
            range: at..at,
            text: "x".to_owned(),
        },
    );
    let marker = |row| starts_like_marker(&buffer, row);
    assert!(!needs_reading(&blocks, &changes, marker));
}

#[test]
fn an_edit_that_could_change_a_marker_reads_the_text_again() {
    let blocks = blocks();

    // Typing at the end of a marker line.
    let mut buffer = Buffer::new(TEXT);
    let at = buffer.point_to_offset(Point { row: 1, column: 12 });
    let changes = changes_of(
        &mut buffer,
        Edit {
            range: at..at,
            text: "x".into(),
        },
    );
    assert!(needs_reading(&blocks, &changes, |row| starts_like_marker(
        &buffer, row
    )));

    // A line break, which moves every marker below it.
    let mut buffer = Buffer::new(TEXT);
    let at = buffer.point_to_offset(Point { row: 2, column: 0 });
    let changes = changes_of(
        &mut buffer,
        Edit {
            range: at..at,
            text: "\n".into(),
        },
    );
    assert!(needs_reading(&blocks, &changes, |row| starts_like_marker(
        &buffer, row
    )));

    // Typing the start of a marker on a line outside the conflicts.
    let mut buffer = Buffer::new(TEXT);
    let at = buffer.point_to_offset(Point { row: 6, column: 0 });
    let changes = changes_of(
        &mut buffer,
        Edit {
            range: at..at,
            text: "=".into(),
        },
    );
    assert!(needs_reading(&blocks, &changes, |row| starts_like_marker(
        &buffer, row
    )));
}

#[test]
fn an_edit_outside_the_conflicts_that_looks_like_nothing_is_skipped() {
    let blocks = blocks();
    let mut buffer = Buffer::new(TEXT);
    let at = buffer.point_to_offset(Point { row: 6, column: 3 });
    let changes = changes_of(
        &mut buffer,
        Edit {
            range: at..at,
            text: "!".into(),
        },
    );
    assert!(!needs_reading(&blocks, &changes, |row| starts_like_marker(
        &buffer, row
    )));
}

#[test]
fn sides_are_named_by_their_labels() {
    assert_eq!(side_label("HEAD", "Current"), "Current (HEAD)");
    assert_eq!(side_label("", "Incoming"), "Incoming");
}

#[test]
fn links_are_written_in_order_with_their_own_words() {
    let labels: Vec<_> = LinkAction::ALL.iter().map(|link| link.label()).collect();
    assert_eq!(
        labels,
        [
            "Accept Current",
            "Accept Incoming",
            "Accept Both",
            "Compare"
        ]
    );
}

#[test]
fn a_view_that_saw_no_conflicts_finds_those_a_reload_wrote() {
    // Another view of the document reloaded the text, which the merge had just changed.
    let mut buffer = Buffer::new("head\nmiddle\ntail\n");
    let mut state = ConflictState::default();
    state.sync(&buffer);
    assert_eq!(state.blocks, []);
    assert!(buffer.replace_with(Buffer::new(TEXT)));
    state.sync(&buffer);
    assert_eq!(state.blocks.len(), 2);
    // The reload took them away again.
    assert!(buffer.replace_with(Buffer::new("head\n")));
    state.sync(&buffer);
    assert_eq!(state.blocks, []);
}

#[test]
fn a_text_without_conflicts_is_not_read_again_for_ordinary_edits() {
    let mut buffer = Buffer::new("head\nmiddle\ntail\n");
    let mut state = ConflictState::default();
    state.sync(&buffer);
    // Typing a whole marker is not noticed until the text is replaced, which is the cost of not
    // reading every edit of every file.
    let at = buffer.len();
    buffer
        .edit([Edit {
            range: at..at,
            text: "<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> topic\n".to_owned(),
        }])
        .expect("edit");
    state.sync(&buffer);
    assert_eq!(state.blocks, []);
}

#[test]
fn conflicts_follow_the_edits_made_while_there_are_some() {
    let mut buffer = Buffer::new(TEXT);
    let mut state = ConflictState::default();
    state.sync(&buffer);
    assert_eq!(state.blocks.len(), 2);
    // Settling the first conflict by hand moves the second one up.
    let range = buffer.point_to_offset(Point { row: 1, column: 0 })
        ..buffer.point_to_offset(Point { row: 6, column: 0 });
    buffer
        .edit([Edit {
            range,
            text: "ours\n".to_owned(),
        }])
        .expect("edit");
    state.sync(&buffer);
    assert_eq!(state.blocks.len(), 1);
    assert_eq!(state.blocks[0].start, 4);
}

#[test]
fn the_conflict_keys_apply_only_while_the_text_has_conflicts() {
    assert!(editor_context(false, None).contains(KEY_CONTEXT));
    assert!(!editor_context(false, None).contains(CONFLICTS_CONTEXT));
    assert!(editor_context(true, None).contains(KEY_CONTEXT));
    assert!(editor_context(true, None).contains(CONFLICTS_CONTEXT));
}

#[test]
fn the_language_joins_the_key_context_by_its_plain_name() {
    let context = editor_context(false, Some(language_key("C++")));
    assert!(context.contains("language"));
    assert_eq!(language_key("Rust"), "rust");
    assert_eq!(language_key("C++"), "c");
    assert_eq!(language_key("Objective-C"), "objective-c");
    assert_eq!(language_key("Shell Script"), "shell-script");
}
