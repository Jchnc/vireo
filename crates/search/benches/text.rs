use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use vireo_search::{SearchOptions, SearchQuery, search};

const FILES: usize = 5_000;
const LINES_PER_FILE: usize = 200;

fn query(text: &str, regex: bool) -> SearchQuery {
    SearchQuery {
        text: text.to_owned(),
        case_sensitive: false,
        whole_word: false,
        regex,
    }
}

fn project_search(c: &mut Criterion) {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut body = String::new();
    for line in 0..LINES_PER_FILE {
        writeln!(
            body,
            "    let value_{line} = compute(index, offset) + {line}; // padding"
        )
        .expect("a string takes writes");
    }
    for file in 0..FILES {
        let folder = dir.path().join(format!("dir{}", file % 50));
        fs::create_dir_all(&folder).expect("directory");
        fs::write(folder.join(format!("file_{file}.rs")), &body).expect("file");
    }

    let options = SearchOptions::default();
    let cancel = AtomicBool::new(false);
    let mut group = c.benchmark_group("search 5k files of 200 lines");
    for (name, query) in [
        ("rare literal", query("value_199 = compute", false)),
        ("common literal", query("offset", false)),
        ("regex", query(r"value_\d+9 = compute", true)),
    ] {
        group.bench_function(name, |b| {
            b.iter(|| {
                black_box(search(dir.path(), &query, &options, &cancel, |found| {
                    black_box(found);
                }))
            });
        });
    }
    group.finish();
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .sample_size(10)
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(5));
    targets = project_search
}
criterion_main!(benches);
