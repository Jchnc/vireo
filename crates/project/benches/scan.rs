use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::time::Duration;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use vireo_project::{ChangeKind, FileIndex, PathChange, ProjectWatcher, list_dir};

const DIRS: usize = 500;
const FILES_PER_DIR: usize = 100;

fn dir_path(root: &Path, dir: usize) -> std::path::PathBuf {
    root.join(format!("group{}", dir % 10))
        .join(format!("module{}", dir / 10 % 10))
        .join(format!("part{dir}"))
}

/// `DIRS` directories of `FILES_PER_DIR` small files each, in a few levels.
fn generate(root: &Path) {
    for dir in 0..DIRS {
        let path = dir_path(root, dir);
        fs::create_dir_all(&path).expect("directory");
        for file in 0..FILES_PER_DIR {
            fs::write(path.join(format!("file_{file}.rs")), "fn main() {}\n").expect("file");
        }
    }
    fs::write(root.join(".gitignore"), "target/\n*.log\n").expect("ignore file");
}

fn scan(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("temp dir");
    generate(dir.path());
    let mut group = c.benchmark_group("project of 50k files");
    group.bench_function("scan", |b| {
        b.iter(|| black_box(FileIndex::scan(dir.path())));
    });

    let index = FileIndex::scan(dir.path());
    assert_eq!(index.len(), DIRS * FILES_PER_DIR + 1);
    let created: Vec<PathChange> = (0..50)
        .map(|file| {
            let path = dir
                .path()
                .join("group0/module0/part0")
                .join(format!("new_{file}.rs"));
            fs::write(&path, "").expect("file");
            PathChange {
                path,
                kind: ChangeKind::Created,
            }
        })
        .collect();
    group.bench_function("apply 50 created files", |b| {
        b.iter_batched(
            || index.clone(),
            |mut index| {
                index.apply(&created);
                index
            },
            BatchSize::LargeInput,
        );
    });

    // A checkout that touches files all over the tree.
    let spread: Vec<PathChange> = (0..DIRS)
        .map(|folder| {
            let path = dir_path(dir.path(), folder).join("spread.rs");
            fs::write(&path, "").expect("file");
            PathChange {
                path,
                kind: ChangeKind::Created,
            }
        })
        .collect();
    group.bench_function("apply 500 created files in 500 folders", |b| {
        b.iter_batched(
            || index.clone(),
            |mut index| {
                index.apply(&spread);
                index
            },
            BatchSize::LargeInput,
        );
    });
    let removed: Vec<PathChange> = (0..DIRS)
        .map(|folder| PathChange {
            path: dir_path(dir.path(), folder).join("file_0.rs"),
            kind: ChangeKind::Removed,
        })
        .collect();
    group.bench_function("apply 500 removed files", |b| {
        b.iter_batched(
            || index.clone(),
            |mut index| {
                index.apply(&removed);
                index
            },
            BatchSize::LargeInput,
        );
    });
    group.bench_function("start watching", |b| {
        b.iter(|| black_box(ProjectWatcher::new(dir.path(), |_| {}).expect("watches")));
    });
    group.finish();

    let wide = tempfile::tempdir().expect("temp dir");
    for file in 0..10_000 {
        fs::write(wide.path().join(format!("entry_{file}.txt")), "").expect("file");
    }
    c.bench_function("list a folder of 10k entries", |b| {
        b.iter(|| black_box(list_dir(wide.path(), wide.path()).expect("listed")));
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(5));
    targets = scan
}
criterion_main!(benches);
