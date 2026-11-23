//! Cost of the startup work that needs no window, to see what the first
//! frame waits for and what can wait for the frame.

use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use vireo_extensions::load_dir;
use vireo_language::LanguageRegistry;
use vireo_theme::{ThemeRegistry, json_schema};
use vireo_workspace::Settings;

fn before_the_first_frame(c: &mut Criterion) {
    let mut group = c.benchmark_group("before the first frame");
    group.bench_function("built-in themes", |b| {
        b.iter(|| black_box(ThemeRegistry::with_builtins()));
    });
    group.bench_function("language registry", |b| {
        b.iter(|| black_box(LanguageRegistry::new()));
    });
    let defaults = Settings::default_file();
    group.bench_function("settings", |b| {
        b.iter(|| black_box(Settings::parse(&defaults)));
    });
    group.finish();
}

fn after_the_first_frame(c: &mut Criterion) {
    let mut group = c.benchmark_group("after the first frame");
    group.bench_function("theme schema", |b| b.iter(|| black_box(json_schema())));
    // Compiled once per process, so only the first call has a cost to show.
    let registry = LanguageRegistry::new();
    let cold = Instant::now();
    registry
        .by_name("rust")
        .expect("rust is bundled")
        .warm_up()
        .expect("queries compile");
    println!("rust queries, compiled once: {:?}", cold.elapsed());
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/extensions");
    group.bench_function("example extensions", |b| {
        b.iter(|| black_box(load_dir(&examples)));
    });
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(20)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2));
    targets = before_the_first_frame, after_the_first_frame
}
criterion_main!(benches);
