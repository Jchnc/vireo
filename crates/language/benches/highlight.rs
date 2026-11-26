use std::fmt::Write as _;
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use vireo_editor_core::{Buffer, Edit};
use vireo_language::{Language, LanguageRegistry, Syntax, Window};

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

/// About `lines` lines of Rust as ordinary code has it: items in modules of
/// about 500 items each, instead of one flat list of thousands.
fn rust_modules(lines: usize) -> String {
    const MODULE_LINES: usize = 6000;
    let body = rust_source(MODULE_LINES);
    let mut text = String::new();
    for index in 0..lines.div_ceil(MODULE_LINES) {
        write!(text, "mod part_{index} {{\n{body}}}\n").expect("a string takes writes");
    }
    text
}

/// About `bytes` of a JSON array of small objects, one per line.
fn json_source(bytes: usize) -> String {
    let record = r#"  {"id": 12345, "name": "example", "tags": ["a", "b", "c"], "nested": {"ok": true, "ratio": 0.25, "none": null}},"#;
    let count = bytes / (record.len() + 1);
    let mut text = String::with_capacity(bytes + 16);
    text.push_str("[\n");
    for _ in 0..count {
        text.push_str(record);
        text.push('\n');
    }
    text.push_str("  {}\n]\n");
    text
}

/// Benchmarks of one language over `text`: parse, reparse after an edit
/// near the middle, highlighting a screenful and the fold ranges.
///
/// The reparse is incremental: the edit reaches the old tree, which is
/// reused, and one changed range comes out. Its cost still grows with the
/// number of siblings of the edited node, since tree-sitter shifts and
/// reduces each of them again, so a flat list of thousands of items takes
/// far longer than the same code in modules.
fn bench_language(c: &mut Criterion, label: &str, language: &Arc<Language>, text: &str) {
    language.warm_up().expect("queries compile");
    let cancel = AtomicBool::new(false);
    let mut buffer = Buffer::new(text);
    let syntax = Syntax::parse(language.clone(), buffer.rope(), None, &cancel).expect("parses");
    let mut group = c.benchmark_group(label);

    group.bench_function("full parse", |b| {
        b.iter(|| {
            black_box(Syntax::parse(
                language.clone(),
                buffer.rope(),
                None,
                &cancel,
            ))
        });
    });

    // One character typed at the end of a line in the middle.
    let before = buffer.version();
    let middle = buffer.line_count() / 2;
    let at = buffer.rope().line_to_byte(middle + 1) - 1;
    buffer
        .edit([Edit {
            range: at..at,
            text: "x".to_owned(),
        }])
        .expect("insert is valid");
    let changes = buffer.changes_since(before).expect("change is logged");
    group.bench_function("incremental reparse after a one-character edit", |b| {
        b.iter_batched(
            || (),
            |()| {
                black_box(Syntax::parse(
                    language.clone(),
                    buffer.rope(),
                    Some((&syntax, &changes)),
                    &cancel,
                ))
            },
            BatchSize::SmallInput,
        );
    });

    let rope = buffer.rope();
    let current = Syntax::parse(language.clone(), rope, None, &cancel).expect("parses");
    let start = rope.line_to_byte(middle);
    let end = rope.line_to_byte(middle + 60);
    group.bench_function("highlights of a 60-line viewport", |b| {
        b.iter(|| black_box(current.highlights(rope, start..end)));
    });
    let (line_start, line_end) = (rope.line_to_byte(middle), rope.line_to_byte(middle + 1));
    group.bench_function("highlights of one line", |b| {
        b.iter(|| black_box(current.highlights(rope, line_start..line_end)));
    });
    group.bench_function("fold ranges of the whole file", |b| {
        b.iter(|| black_box(current.fold_ranges(rope)));
    });
    group.finish();
}

/// About `bytes` of minified JavaScript on one line.
fn minified_source(bytes: usize) -> String {
    let mut text = String::with_capacity(bytes + 64);
    let mut index = 0;
    while text.len() < bytes {
        write!(
            text,
            "function f{index}(a,b){{var c=a+{index};for(var d=0;d<b;d++){{c+=d*{index}}}return c}}"
        )
        .expect("a string takes writes");
        index += 1;
    }
    text
}

/// What it costs to colour a file that is one very long line. The editor
/// colours only the start of such a line, so it asks for the colours of that
/// start alone: the first 4 KiB, against the whole line.
fn bench_long_line(c: &mut Criterion) {
    const COLORED: usize = 4 * 1024;
    let registry = LanguageRegistry::new();
    let javascript = registry
        .by_name("javascript")
        .expect("javascript is bundled");
    javascript.warm_up().expect("queries compile");
    let buffer = Buffer::new(&minified_source(3 << 20));
    let cancel = AtomicBool::new(false);
    let syntax = Syntax::parse(javascript, buffer.rope(), None, &cancel).expect("parses");
    let rope = buffer.rope();
    let mut group = c.benchmark_group("minified javascript, one line of 3 MB");
    group.bench_function("highlights of the colored start", |b| {
        b.iter(|| black_box(syntax.highlights(rope, 0..COLORED)));
    });
    group.bench_function("highlights of the whole line", |b| {
        b.iter(|| black_box(syntax.highlights(rope, 0..rope.len_bytes())));
    });
    group.finish();
}

/// What it costs to color the screen of a file over the size that is parsed,
/// where a stretch around it is parsed instead, in Rust and in JSON.
fn bench_window(c: &mut Criterion) {
    let registry = LanguageRegistry::new();
    let mut group = c.benchmark_group("a screen of a file of 12 MB");
    for (name, text) in [
        ("rust", rust_source(150_000)),
        ("json", json_source(12 << 20)),
    ] {
        let language = registry.by_name(name).expect("bundled");
        language.warm_up().expect("queries compile");
        let rope = Buffer::new(&text).rope().clone();
        let at = rope.len_bytes() / 2;
        let screen = at..at + 4_000;
        group.bench_function(format!("{name}: parse the stretch around it"), |b| {
            b.iter(|| black_box(Window::around(language.clone(), &rope, &screen)));
        });
        let window = Window::around(language.clone(), &rope, &screen).expect("parses");
        group.bench_function(format!("{name}: highlights of it from the stretch"), |b| {
            b.iter(|| black_box(window.highlights(&screen)));
        });
    }
    group.finish();
}

fn highlight(c: &mut Criterion) {
    bench_long_line(c);
    bench_window(c);
    let registry = LanguageRegistry::new();
    let rust = registry.by_name("rust").expect("rust is bundled");
    let json = registry.by_name("json").expect("json is bundled");
    bench_language(c, "rust 10k lines", &rust, &rust_source(10_000));
    bench_language(c, "rust 50k lines", &rust, &rust_source(50_000));
    bench_language(c, "rust 50k lines in modules", &rust, &rust_modules(50_000));
    bench_language(c, "json 3 MB", &json, &json_source(3 << 20));
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3));
    targets = highlight
}
criterion_main!(benches);
