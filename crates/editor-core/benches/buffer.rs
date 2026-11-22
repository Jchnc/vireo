use std::hint::black_box;
use std::time::Duration;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use vireo_editor_core::{Buffer, Edit};

fn source(bytes: usize) -> String {
    let line = "let value = compute(index, offset) + 42; // padding\n";
    line.repeat(bytes / line.len())
}

fn typing_at_end(c: &mut Criterion) {
    let buffer = Buffer::new(&source(1 << 20));
    c.bench_function("type 10k chars at end of 1 MB", |b| {
        b.iter_batched(
            || buffer.clone(),
            |mut buffer| {
                for _ in 0..10_000 {
                    let end = buffer.len();
                    buffer
                        .edit([Edit {
                            range: end..end,
                            text: "x".to_owned(),
                        }])
                        .expect("insert at the end is valid");
                }
                black_box(buffer)
            },
            BatchSize::LargeInput,
        );
    });
}

fn multi_cursor_edit(c: &mut Criterion) {
    let buffer = Buffer::new(&source(10 << 20));
    let step = buffer.len() / 1000;
    c.bench_function("1k edits in one call on 10 MB", |b| {
        b.iter_batched(
            || buffer.clone(),
            |mut buffer| {
                let edits = (0..1000).map(|i| Edit {
                    range: i * step..i * step + 3,
                    text: "XY".to_owned(),
                });
                black_box(buffer.edit(edits).expect("edits are valid"));
                buffer
            },
            BatchSize::LargeInput,
        );
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .measurement_time(Duration::from_secs(3));
    targets = typing_at_end, multi_cursor_edit
}
criterion_main!(benches);
