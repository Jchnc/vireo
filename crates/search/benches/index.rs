//! Building the trigram index of a large tree, and searching it with and
//! without the index.
//!
//! The tree is made once, 50,000 source-like files in the temporary folder,
//! and kept for the next run; delete `vireo-bench-index-50k` there to make it
//! again.

use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use vireo_search::{
    IndexHandle, IndexLimits, IndexStatus, SearchOptions, SearchQuery, search, search_indexed,
};

const FILES: usize = 50_000;
const FOLDERS: usize = 500;
const LINES_PER_FILE: usize = 40;
const MARKER: &str = "complete-2";

/// A word that only one file has.
const NEEDLE: &str = "zephyrine_quasar_handler";
/// A word that one file in twenty has.
const OCCASIONAL: &str = "plugin_registry";

/// A small deterministic generator, so every run reads the same tree.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % bound as u64).expect("fits")
    }
}

fn vocabulary() -> Vec<String> {
    const SYLLABLES: &[&str] = &[
        "ba", "ce", "di", "fo", "gu", "ha", "je", "ki", "lo", "mu", "na", "pe", "qui", "ro", "sa",
        "te", "vu", "wa", "xe", "yo", "zi", "bra", "cle", "dro", "fri", "gla", "pro", "str", "tre",
        "an", "el", "in", "or", "un", "ex", "al", "ar", "en", "is",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    (0..4000)
        .map(|_| {
            (0..2 + rng.below(3))
                .map(|_| SYLLABLES[rng.below(SYLLABLES.len())])
                .collect::<String>()
        })
        .collect()
}

fn file_text(file: usize, words: &[String]) -> String {
    let mut rng =
        Rng(0x1234_5678_9ABC_DEF1 ^ (file as u64 + 1).wrapping_mul(0x2545_F491_4F6C_DD1D));
    let mut text = String::with_capacity(LINES_PER_FILE * 64);
    for line in 0..LINES_PER_FILE {
        let pick = |rng: &mut Rng| &words[rng.below(words.len())];
        let [first, second, third, fourth, fifth] = std::array::from_fn(|_| pick(&mut rng));
        let number = rng.below(10_000);
        match line % 4 {
            0 => writeln!(
                text,
                "    let value_{first}_{second} = compute({third}, offset) + {number}; // {fourth}"
            ),
            1 => writeln!(
                text,
                "pub fn {first}_{second}(request: &{third}, {fourth}: usize) -> {fifth} {{"
            ),
            2 => writeln!(
                text,
                "    if {first}.{second}() == {number} {{ return {third}::{fourth}(); }}"
            ),
            _ => writeln!(text, "}} // end of {first} for {second} in {third}"),
        }
        .expect("a string takes writes");
    }
    if file.is_multiple_of(20) {
        writeln!(text, "    register({OCCASIONAL}, {file});").expect("a string takes writes");
    }
    if file == FILES / 2 {
        writeln!(text, "fn {NEEDLE}() {{}}").expect("a string takes writes");
    }
    text
}

fn make_tree(root: &Path) {
    let words = vocabulary();
    let threads = thread::available_parallelism().map_or(4, usize::from);
    thread::scope(|scope| {
        for lane in 0..threads {
            let words = &words;
            scope.spawn(move || {
                for file in (lane..FILES).step_by(threads) {
                    let folder = root.join(format!("dir{}", file % FOLDERS));
                    fs::create_dir_all(&folder).expect("folder");
                    let name = folder.join(format!("file_{file}.rs"));
                    fs::write(name, file_text(file, words)).expect("file");
                }
            });
        }
    });
    fs::write(root.join(MARKER), "").expect("marker");
}

fn fixture() -> PathBuf {
    let root = std::env::temp_dir().join("vireo-bench-index-50k");
    if !root.join(MARKER).exists() {
        eprintln!("making {FILES} files in {}", root.display());
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture folder");
        make_tree(&root);
        // Files that have been there a while are the ones the index trusts.
        settle(&root);
    }
    root
}

fn settle(root: &Path) {
    let when = std::time::SystemTime::now() - Duration::from_secs(3600);
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).expect("read dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
                let _ = file.set_modified(when);
            }
        }
    }
}

fn query(text: &str, regex: bool) -> SearchQuery {
    SearchQuery {
        text: text.to_owned(),
        case_sensitive: false,
        whole_word: false,
        regex,
    }
}

fn report_build(root: &Path) -> IndexHandle {
    let handle = IndexHandle::default();
    let mut times = Vec::new();
    for _ in 0..3 {
        let started = Instant::now();
        handle.build(root, IndexLimits::default());
        times.push(started.elapsed());
    }
    times.sort();
    let IndexStatus::Ready(stats) = handle.status() else {
        panic!("the index is ready");
    };
    eprintln!(
        "index of {} files ({} MiB of text): built in {:.2?} (best of 3: {:.2?}), \
         {} trigrams, about {} MiB, complete: {}",
        stats.files,
        stats.bytes >> 20,
        times[1],
        times[0],
        stats.trigrams,
        stats.memory >> 20,
        stats.complete,
    );
    handle
}

fn project_search(c: &mut Criterion) {
    let root = fixture();
    let handle = report_build(&root);
    let options = SearchOptions::default();
    let cancel = AtomicBool::new(false);

    let mut group = c.benchmark_group("search 50k files");
    for (name, query) in [
        ("literal in 1 file", query(NEEDLE, false)),
        ("literal in 1 file in 20", query(OCCASIONAL, false)),
        ("literal in every file", query("offset", false)),
        (
            "regex around a literal",
            query(r"fn zephyrine_\w+_handler", true),
        ),
        ("regex without one", query(r"\d{5}\.\d{5}", true)),
    ] {
        group.bench_function(format!("{name}, scanned"), |b| {
            b.iter(|| {
                black_box(search(&root, &query, &options, &cancel, |found| {
                    black_box(found);
                }))
            });
        });
        group.bench_function(format!("{name}, indexed"), |b| {
            b.iter(|| {
                black_box(search_indexed(
                    &root,
                    &query,
                    &options,
                    &handle,
                    &cancel,
                    |found| {
                        black_box(found);
                    },
                ))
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
        .measurement_time(Duration::from_secs(10));
    targets = project_search
}
criterion_main!(benches);
