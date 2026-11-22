use std::{hint::black_box, sync::atomic::AtomicBool};

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use ropey::Rope;
use vireo_editor_core::{Buffer, Edit};
use vireo_language::{LanguageRegistry, Syntax};

/// About `lines` lines of ordinary Rust: items, comments, strings, numbers.
fn rust_source(lines: usize) -> String {
    let item = "\
/// Computes the weighted sum of `values`.
pub fn weighted_sum(values: &[u32], weight: u64) -> u64 {
    let mut total = 0u64; // running total
    for (index, value) in values.iter().enumerate() {
        total += u64::from(*value) * weight + index as u64;
    }
    if total > 1_000_000 {
        println!(\"large total: {}\", total);
    }
    total
}

";
    let per_item = item.lines().count();
    item.repeat(lines / per_item)
}

fn highlight(c: &mut Criterion) {
    let registry = LanguageRegistry::new();
    let rust = registry.by_name("rust").expect("rust is bundled");
    rust.warm_up().expect("rust queries compile");
    let cancel = AtomicBool::new(false);

    let text = rust_source(10_000);
    let mut buffer = Buffer::new(&text);
    let syntax = Syntax::parse(rust.clone(), buffer.rope(), None, &cancel).expect("parses");

    c.bench_function("full parse of 10k lines of Rust", |b| {
        b.iter(|| black_box(Syntax::parse(rust.clone(), buffer.rope(), None, &cancel)));
    });

    // One character typed at the end of a trailing comment, mid-file.
    let before = buffer.version();
    let at = buffer.rope().line_to_byte(6_003) - 1;
    buffer
        .edit([Edit {
            range: at..at,
            text: "x".to_owned(),
        }])
        .expect("insert is valid");
    let changes = buffer.changes_since(before).expect("change is logged");
    c.bench_function("incremental reparse after a one-character edit", |b| {
        b.iter_batched(
            || (),
            |()| {
                black_box(Syntax::parse(
                    rust.clone(),
                    buffer.rope(),
                    Some((&syntax, &changes)),
                    &cancel,
                ))
            },
            BatchSize::SmallInput,
        );
    });

    let rope: &Rope = buffer.rope();
    let current = Syntax::parse(rust.clone(), rope, None, &cancel).expect("parses");
    let start = rope.line_to_byte(5_000);
    let end = rope.line_to_byte(5_100);
    c.bench_function("highlights of a 100-line viewport in 10k lines", |b| {
        b.iter(|| black_box(current.highlights(rope, start..end)));
    });
}

criterion_group!(benches, highlight);
criterion_main!(benches);
