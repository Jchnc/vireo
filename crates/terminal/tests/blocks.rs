//! The commands of a shell with integration as blocks of the screen, from the marks it prints.

use std::fmt::Write as _;
use std::time::Duration;

use vireo_terminal::{Block, BlockState, Blocks, RowPoint, SelectionKind, Terminal};

const BEL: &str = "\x07";

fn mark(text: &str) -> String {
    format!("\x1b]{text}{BEL}")
}

/// What a shell with the minimal prompt prints before it waits for a command.
fn prompt(folder: &str) -> String {
    format!(
        "{}{}\u{203a} {}",
        mark(&format!("633;P;Cwd={folder}")),
        mark("133;A"),
        mark("133;B")
    )
}

/// The command as it is typed and entered, and what it prints, ending with the code.
fn command(text: &str, output: &str, code: i32) -> String {
    format!(
        "{text}\r\n{}{}{output}{}",
        mark("133;C"),
        mark(&format!("633;E;{text}")),
        mark(&format!("133;D;{code}"))
    )
}

fn state_of(block: &Block) -> String {
    match block.state {
        BlockState::Prompt => "prompt".to_owned(),
        BlockState::Running { .. } => "running".to_owned(),
        BlockState::Finished { code, .. } => format!("finished {code:?}"),
        BlockState::Empty => "empty".to_owned(),
    }
}

fn output_of(terminal: &Terminal, block: &Block) -> String {
    terminal.text_of_rows(block.output_start, block.end)
}

fn blocks_of(terminal: &Terminal) -> Blocks {
    terminal.blocks().expect("a shell with integration")
}

#[test]
fn a_screen_without_marks_has_no_blocks() {
    let terminal = Terminal::headless(40, 10);
    terminal.feed(b"plain output\r\n");

    assert_eq!(terminal.blocks(), None);
}

#[test]
fn each_command_is_a_block_with_its_output_and_the_prompt_is_the_last() {
    let terminal = Terminal::headless(40, 12);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("echo hi", "hi\r\nthere\r\n", 0).as_bytes());
    terminal.feed(prompt("/work/sub").as_bytes());
    terminal.feed(command("false", "", 1).as_bytes());
    terminal.feed(prompt("/work/sub").as_bytes());

    let blocks = blocks_of(&terminal);

    let items = &blocks.items;
    assert_eq!(items.len(), 3);
    assert_eq!(
        items.iter().map(state_of).collect::<Vec<_>>(),
        ["finished Some(0)", "finished Some(1)", "prompt"]
    );
    assert_eq!(items[0].command.as_deref(), Some("echo hi"));
    assert_eq!(items[0].cwd.as_deref(), Some("/work"));
    assert_eq!(items[1].cwd.as_deref(), Some("/work/sub"));
    assert_eq!(output_of(&terminal, &items[0]), "hi\nthere");
    assert_eq!(output_of(&terminal, &items[1]), "");
    // The rows of a block are the ones after the block before it, as the screen has them.
    assert_eq!(items[0].start, 0);
    assert_eq!(items[0].output_start, 1);
    assert_eq!(items[0].end, items[1].start);
    assert_eq!(items[1].start, 3);
    assert_eq!(items[2].start, 4);
    assert_eq!(blocks.end, 5);
    assert!(blocks.input_empty);
    // What the prompt printed is where the command is typed.
    assert_eq!(items[2].input, Some(RowPoint { row: 4, column: 2 }));
}

#[test]
fn the_command_is_read_from_the_screen_until_the_shell_says_what_it_was() {
    let terminal = Terminal::headless(40, 8);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(format!("cargo test -p api\r\n{}", mark("133;C")).as_bytes());

    let blocks = blocks_of(&terminal);

    assert!(matches!(blocks.items[0].state, BlockState::Running { .. }));
    assert_eq!(
        blocks.items[0].command.as_deref(),
        Some("cargo test -p api")
    );
    // Its output is what comes after, as far as the cursor.
    terminal.feed(b"Compiling\r\n");
    let blocks = blocks_of(&terminal);
    assert_eq!(output_of(&terminal, &blocks.items[0]), "Compiling");
}

#[test]
fn a_prompt_nothing_was_entered_at_is_left_out() {
    let terminal = Terminal::headless(40, 8);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(b"\r\n");
    terminal.feed(prompt("/work").as_bytes());

    let blocks = blocks_of(&terminal);

    assert_eq!(
        blocks.items.iter().map(state_of).collect::<Vec<_>>(),
        ["empty", "prompt"]
    );
}

#[test]
fn a_command_that_started_a_program_for_the_whole_screen_is_drawn_as_the_screen() {
    let terminal = Terminal::headless(40, 8);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(format!("vim\r\n{}", mark("133;C")).as_bytes());
    assert!(terminal.blocks().is_some());

    terminal.feed(b"\x1b[?1049h~");
    assert_eq!(terminal.blocks(), None);
    // Marks printed over it are not of the shell.
    terminal.feed(mark("133;A").as_bytes());

    terminal.feed(b"\x1b[?1049l");
    let blocks = blocks_of(&terminal);
    assert_eq!(blocks.items.len(), 1);
}

#[test]
fn blocks_keep_their_rows_as_output_scrolls_into_the_history() {
    let terminal = Terminal::headless(40, 6);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("seq 1 3", "1\r\n2\r\n3\r\n", 0).as_bytes());
    let before = blocks_of(&terminal).items[0].clone();

    let mut flood = String::new();
    for line in 0..200 {
        let _ = write!(flood, "line {line}\r\n");
    }
    terminal.feed(flood.as_bytes());
    terminal.feed(prompt("/work").as_bytes());

    let blocks = blocks_of(&terminal);
    assert_eq!(blocks.items[0].start, before.start);
    assert_eq!(
        output_of(&terminal, &blocks.items[0]).lines().count(),
        3 + 200
    );
    assert_eq!(blocks.items[1].start, blocks.items[0].end);
}

#[test]
fn blocks_whose_lines_left_the_history_are_dropped() {
    let terminal = Terminal::headless(40, 6);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("old", "x\r\n", 0).as_bytes());
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("new", "y\r\n", 0).as_bytes());
    let mut flood = String::new();
    // More than the history holds.
    for line in 0..12_000 {
        let _ = write!(flood, "{line}\r\n");
    }
    terminal.feed(flood.as_bytes());
    terminal.feed(prompt("/work").as_bytes());

    let blocks = blocks_of(&terminal);

    // The first two went out of the history; the third, whose output is the flood, is cut at the
    // start but still there with the command as it was.
    assert_eq!(blocks.items.len(), 2, "{blocks:#?}");
    assert_eq!(blocks.items[0].start, 0);
    assert_eq!(blocks.items[0].command.as_deref(), Some("new"));
    assert_eq!(blocks.items[1].state, BlockState::Prompt);
    let kept = output_of(&terminal, &blocks.items[0]);
    assert!(
        kept.ends_with("11999"),
        "{}",
        &kept[kept.len().saturating_sub(20)..]
    );
}

#[test]
fn marks_split_between_two_reads_are_still_found() {
    let terminal = Terminal::headless(40, 8);
    let whole = format!("{}{}", prompt("/work"), command("ls", "a\r\n", 0));
    let bytes = whole.as_bytes();

    for piece in bytes.chunks(3) {
        terminal.feed(piece);
    }

    let blocks = blocks_of(&terminal);
    assert_eq!(state_of(&blocks.items[0]), "finished Some(0)");
    assert_eq!(output_of(&terminal, &blocks.items[0]), "a");
}

#[test]
fn a_command_without_a_newline_at_the_end_of_its_output_does_not_lose_it() {
    let terminal = Terminal::headless(40, 8);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("printf hi", "hi", 0).as_bytes());

    let blocks = blocks_of(&terminal);

    assert_eq!(output_of(&terminal, &blocks.items[0]), "hi");
}

#[test]
fn blank_lines_at_the_end_of_a_finished_output_are_not_part_of_the_block() {
    let terminal = Terminal::headless(40, 12);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("echo", "a\r\n\r\n\r\n", 0).as_bytes());
    terminal.feed(prompt("/work").as_bytes());

    let blocks = blocks_of(&terminal);

    let first = &blocks.items[0];
    assert_eq!(first.end - first.output_start, 1);
    assert_eq!(blocks.items[1].start, first.output_start + 3);
}

#[test]
fn blocks_follow_their_lines_when_the_columns_change() {
    let terminal = Terminal::headless(40, 10);
    terminal.feed(prompt("/work").as_bytes());
    let long = "0123456789012345678901234567890123456789012345";
    terminal.feed(command("cat long", &format!("{long}\r\nshort\r\n"), 0).as_bytes());
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("next", "n\r\n", 0).as_bytes());
    terminal.feed(prompt("/work").as_bytes());
    let before = blocks_of(&terminal);

    // The long line is two rows at 40 columns and three at 20.
    terminal.resize(20, 10, 8, 16);

    let after = blocks_of(&terminal);
    assert_eq!(after.items.len(), before.items.len());
    assert_eq!(
        terminal.text_of_rows(after.items[0].output_start, after.items[0].end),
        format!("{long}\nshort")
    );
    assert_eq!(output_of(&terminal, &after.items[1]), "n");
    assert!(after.items[1].start > before.items[1].start);

    // And back.
    terminal.resize(40, 10, 8, 16);
    let again = blocks_of(&terminal);
    assert_eq!(again.items[1].start, before.items[1].start);
    assert_eq!(output_of(&terminal, &again.items[1]), "n");
}

#[test]
fn clearing_the_terminal_forgets_the_blocks_above_the_prompt() {
    let terminal = Terminal::headless(40, 8);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(command("a", "x\r\n", 0).as_bytes());
    terminal.feed(prompt("/work").as_bytes());

    terminal.clear();

    let blocks = blocks_of(&terminal);
    assert_eq!(blocks.items.len(), 1);
    assert_eq!(blocks.items[0].state, BlockState::Prompt);
}

#[test]
fn a_running_command_shows_how_long_it_has_run_and_a_finished_one_how_long_it_took() {
    let terminal = Terminal::headless(40, 8);
    terminal.feed(prompt("/work").as_bytes());
    terminal.feed(format!("sleep\r\n{}", mark("133;C")).as_bytes());
    let BlockState::Running { since } = blocks_of(&terminal).items[0].state else {
        panic!("a running command");
    };
    std::thread::sleep(Duration::from_millis(30));
    terminal.feed(mark("133;D;0").as_bytes());

    let BlockState::Finished { code, took } = blocks_of(&terminal).items[0].state else {
        panic!("a finished command");
    };

    assert_eq!(code, Some(0));
    assert!(took >= Duration::from_millis(30), "{took:?}");
    assert!(since.elapsed() >= took);
}

#[test]
fn rows_are_read_and_selected_by_their_place_in_the_history() {
    let terminal = Terminal::headless(20, 4);
    let mut text = String::new();
    for line in 0..30 {
        let _ = write!(text, "row {line}\r\n");
    }
    terminal.feed(text.as_bytes());

    let window = terminal.window(10, 3);
    assert_eq!(window.text(), "row 10\nrow 11\nrow 12");
    assert_eq!(terminal.row_text(12).expect("a row").text(), "row 12");
    assert_eq!(terminal.row_text(1_000), None);

    terminal.start_selection_at(RowPoint { row: 11, column: 4 }, SelectionKind::Simple);
    terminal.update_selection_at(RowPoint { row: 12, column: 5 });
    assert_eq!(terminal.selected_text().as_deref(), Some("11\nrow 12"));
    let spans = terminal.window(10, 3).selection;
    assert_eq!(
        spans.iter().map(|span| span.line).collect::<Vec<_>>(),
        [1, 2]
    );
    // Lines outside the window are not in it.
    assert_eq!(terminal.window(20, 3).selection, Vec::new());
    assert_eq!(terminal.text_of_rows(10, 13), "row 10\nrow 11\nrow 12");
    assert_eq!(terminal.text_of_rows(5, 5), "");
}
