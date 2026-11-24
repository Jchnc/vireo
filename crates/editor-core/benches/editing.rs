use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use vireo_editor_core::{Buffer, ClipboardText, Edit, Editor, FindQuery};

const CURSORS: usize = 1_000;

fn source(bytes: usize) -> String {
    let line = "let value = compute(index, offset) + 42; // padding\n";
    line.repeat(bytes / line.len())
}

/// An editor over `bytes` of text with one cursor at the start of each of
/// `CURSORS` evenly spaced lines.
fn with_cursors(bytes: usize) -> Editor {
    let mut editor = Editor::new(Buffer::new(&source(bytes)));
    let step = editor.buffer().line_count() / CURSORS;
    for index in 0..CURSORS {
        let offset = editor.buffer().rope().line_to_byte(index * step) + 4;
        editor.add_cursor(offset);
    }
    editor
}

fn multi_cursor(c: &mut Criterion) {
    let template = with_cursors(10 << 20);
    let mut group = c.benchmark_group("1k cursors in 10 MB");
    group.bench_function("place cursors", |b| {
        b.iter(|| black_box(with_cursors(1 << 20)));
    });
    group.bench_function("type a character", |b| {
        b.iter_batched(
            || template.clone(),
            |mut editor| {
                editor.type_text("x");
                editor
            },
            BatchSize::LargeInput,
        );
    });
    group.bench_function("backspace", |b| {
        b.iter_batched(
            || template.clone(),
            |mut editor| {
                editor.backspace();
                editor
            },
            BatchSize::LargeInput,
        );
    });
    group.bench_function("undo and redo", |b| {
        b.iter_batched(
            || {
                let mut editor = template.clone();
                editor.type_text("x");
                editor
            },
            |mut editor| {
                editor.undo();
                editor.redo();
                editor
            },
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

fn paste(c: &mut Criterion) {
    let editor = Editor::new(Buffer::new(&source(10 << 20)));
    let clip = ClipboardText {
        text: source(1 << 20),
        line_mode: false,
        first_line_indent: None,
    };
    c.bench_function("paste 1 MB into 10 MB", |b| {
        b.iter_batched(
            || editor.clone(),
            |mut editor| {
                editor.paste(&clip);
                editor
            },
            BatchSize::LargeInput,
        );
    });
}

fn find(c: &mut Criterion) {
    let editor = Editor::new(Buffer::new(&source(10 << 20)));
    let mut group = c.benchmark_group("find in 10 MB");
    for (name, query) in [
        (
            "literal",
            FindQuery {
                text: "offset".to_owned(),
                ..FindQuery::default()
            },
        ),
        (
            "case-insensitive whole word",
            FindQuery {
                text: "Compute".to_owned(),
                whole_word: true,
                ..FindQuery::default()
            },
        ),
        (
            "regex",
            FindQuery {
                text: r"\d+\s*//".to_owned(),
                regex: true,
                ..FindQuery::default()
            },
        ),
    ] {
        group.bench_function(name, |b| {
            b.iter(|| black_box(editor.find_all(&query).expect("query is valid")));
        });
    }
    group.finish();
}

fn change_log(c: &mut Criterion) {
    let mut buffer = Buffer::new(&source(1 << 20));
    let before = buffer.version();
    for index in 0..200 {
        let at = index * 100;
        buffer
            .edit([Edit {
                range: at..at,
                text: "x".to_owned(),
            }])
            .expect("insert is valid");
    }
    c.bench_function("changes since 200 edits", |b| {
        b.iter(|| black_box(buffer.changes_since(before)));
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    targets = multi_cursor, paste, find, change_log
}
criterion_main!(benches);
