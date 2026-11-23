use std::fs;
use std::hint::black_box;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use vireo_git::Repository;

const FILES: usize = 10_000;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=bench",
            "-c",
            "user.email=bench@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

fn status(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    git(root, &["init", "--quiet"]);
    for file in 0..FILES {
        let folder = root.join(format!("dir{}", file % 100));
        fs::create_dir_all(&folder).expect("directory");
        fs::write(
            folder.join(format!("file_{file}.rs")),
            format!("fn f{file}() {{}}\n"),
        )
        .expect("file");
    }
    git(root, &["add", "-A"]);
    git(root, &["commit", "--quiet", "-m", "base"]);
    let repo = Repository::discover(root)
        .expect("discovers")
        .expect("a repository");

    c.bench_function("status of 10k files, clean", |b| {
        b.iter(|| black_box(repo.status().expect("status")));
    });

    // A fifth of the files modified and 2,000 new ones.
    for file in (0..FILES).step_by(5) {
        let path = root.join(format!("dir{}/file_{file}.rs", file % 100));
        fs::write(path, format!("fn f{file}() {{ changed }}\n")).expect("modify");
    }
    for file in 0..2_000 {
        fs::write(root.join(format!("dir{}/new_{file}.rs", file % 100)), "").expect("new");
    }
    c.bench_function("status of 10k files, 4k changes", |b| {
        b.iter(|| black_box(repo.status().expect("status")));
    });
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(5));
    targets = status
}
criterion_main!(benches);
