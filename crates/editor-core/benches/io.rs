//! Load benchmarks on a generated large file.
//!
//! The file size in MiB comes from `VIREO_BENCH_LARGE_MB` (default 1024); lower
//! it for quick local runs. The file lives in a temp dir removed on exit.

use criterion::{Criterion, criterion_group, criterion_main};
use std::fs::File;
use std::hint::black_box;
use std::io::{BufWriter, Write};
use std::path::Path;
use vireo_editor_core::{load, load_preview};

fn generate(path: &Path, megabytes: usize) {
    let mut writer = BufWriter::new(File::create(path).expect("create bench file"));
    let target = megabytes * 1024 * 1024;
    let mut written = 0;
    let mut line_no = 0usize;
    while written < target {
        let line = format!(
            "    let value_{line_no} = compute(&context, {line_no}, \"item\").unwrap_or_default(); // héllo\n"
        );
        writer.write_all(line.as_bytes()).expect("write bench file");
        written += line.len();
        line_no += 1;
    }
    writer.flush().expect("flush bench file");
}

fn bench_io(c: &mut Criterion) {
    let megabytes = std::env::var("VIREO_BENCH_LARGE_MB")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(1024);
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join("large.rs");
    generate(&path, megabytes);

    let mut group = c.benchmark_group("io");
    group.sample_size(10);
    group.bench_function("load_preview_256k", |b| {
        b.iter(|| load_preview(black_box(&path), 256 * 1024).expect("preview"));
    });
    group.bench_function("load_full", |b| {
        b.iter(|| load(black_box(&path)).expect("load"));
    });
    group.finish();
}

criterion_group!(benches, bench_io);
criterion_main!(benches);
