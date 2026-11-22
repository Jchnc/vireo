use std::hint::black_box;
use std::sync::Arc;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use vireo_search::PathMatcher;

const CRATES: [&str; 8] = [
    "editor-core",
    "editor-view",
    "workspace",
    "platform",
    "search",
    "project",
    "theme",
    "terminal",
];
const MODULES: [&str; 8] = [
    "buffer",
    "cursor",
    "render",
    "layout",
    "input",
    "syntax",
    "history",
    "selection",
];

fn synthetic_paths(count: usize) -> Vec<Arc<str>> {
    (0..count)
        .map(|i| {
            let krate = CRATES[i % CRATES.len()];
            let module = MODULES[(i / CRATES.len()) % MODULES.len()];
            let group = i / 64;
            Arc::from(format!(
                "crates/{krate}/src/{module}/part{group}/{module}_{i}.rs"
            ))
        })
        .collect()
}

fn rank_paths(c: &mut Criterion) {
    let paths = synthetic_paths(100_000);
    let mut matcher = PathMatcher::new();
    let mut group = c.benchmark_group("rank 100k paths");
    for query in ["main", "edcore buf", "render_4242", "zzz"] {
        group.bench_function(query, |b| {
            b.iter(|| black_box(matcher.rank(black_box(query), &paths, 100)));
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(20)
        .measurement_time(Duration::from_secs(3));
    targets = rank_paths
}
criterion_main!(benches);
