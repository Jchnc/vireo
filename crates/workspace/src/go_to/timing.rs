//! How long the picker takes to answer a keystroke in a project of 50,000
//! files. Run with `cargo xtask bench workspace`, which runs the ignored
//! timing tests of the crate in release mode.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vireo_git::{Branch, BranchKind};
use vireo_lsp::lsp_types::SymbolKind;
use vireo_search::PathSearch;

use super::assemble::{Inputs, assemble};
use super::entries::{CommandEntry, CommandId, SymbolEntry};
use super::files::{Folders, rank, recent_hits};
use super::frecency::Ranked;
use super::query::Query;
use super::standing::{OpenFile, boosts};

const FILES: usize = 50_000;
const SAMPLES: usize = 9;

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

/// Sorted paths like those of a large workspace of crates.
fn synthetic_paths(count: usize) -> Vec<Arc<str>> {
    let mut paths: Vec<Arc<str>> = (0..count)
        .map(|i| {
            let krate = CRATES[i % CRATES.len()];
            let module = MODULES[(i / CRATES.len()) % MODULES.len()];
            let group = i / 64;
            Arc::from(format!(
                "crates/{krate}/src/{module}/part{group}/{module}_{i}.rs"
            ))
        })
        .collect();
    paths.sort_unstable();
    paths
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

fn commands(count: usize) -> Vec<CommandEntry> {
    (0..count)
        .map(|at| CommandEntry {
            id: CommandId::Extension(format!("command-{at}")),
            label: format!("Category {}: Command number {at}", at % 12).into(),
            keys: None,
            frecency: 0.0,
            suggested: false,
            aliases: &[],
        })
        .collect()
}

fn symbols(count: usize) -> Vec<SymbolEntry> {
    (0..count)
        .map(|at| SymbolEntry {
            name: format!("symbol_{at}_name").into(),
            container: None,
            kind: SymbolKind::FUNCTION,
            offset: at * 40,
        })
        .collect()
}

fn branches(count: usize) -> Vec<Branch> {
    (0..count)
        .map(|at| Branch {
            name: format!("feature/branch-{at}"),
            kind: BranchKind::Local,
            current: at == 0,
            upstream: None,
            ahead: 0,
            behind: 0,
            id: "abc1234".into(),
            subject: "Fix the parser".into(),
            date: "2 hours ago".into(),
        })
        .collect()
}

/// What the files and the other sections cost, one character at a time.
#[test]
#[ignore = "timing report"]
fn timing_of_typing_into_the_picker() {
    let paths = synthetic_paths(FILES);
    let root = Folders::single(PathBuf::from("project"));
    let query = "render_4242";
    let (commands, symbols, branches) = (commands(300), symbols(5_000), branches(60));

    println!(
        "{:<46} {:>12}",
        "typing `render_4242` in 50,000 files", "median"
    );
    let mut files = vec![Vec::new(); query.len()];
    let mut sections = vec![Vec::new(); query.len()];
    for _ in 0..SAMPLES {
        // One search lives through the whole query, as it does in the picker.
        let search = Mutex::new(PathSearch::new());
        for end in 1..=query.len() {
            let typed = &query[..end];
            let start = Instant::now();
            let (hits, total) = rank(&search, typed, &paths, &[], &root);
            files[end - 1].push(start.elapsed());

            let start = Instant::now();
            let inputs = Inputs {
                editing: Some("main.rs"),
                recent: &[],
                files: &hits,
                files_total: total,
                jump: None,
                commands: &commands,
                frequent: &[],
                tools: &[],
                symbols: &symbols,
                branches: &branches,
                workspace: &[],
            };
            std::hint::black_box(assemble(&Query::parse(typed), &inputs));
            sections[end - 1].push(start.elapsed());
        }
    }
    let mut worst = Duration::ZERO;
    for (end, (files, sections)) in files.into_iter().zip(sections).enumerate() {
        let (files, sections) = (median(files), median(sections));
        worst = worst.max(files).max(sections);
        println!(
            "  {:<44} {:>12.2?}",
            format!("`{}`: files in the background", &query[..=end]),
            files
        );
        println!(
            "  {:<44} {:>12.2?}",
            "   symbols, commands, branches (in the UI)", sections
        );
    }
    println!("{:<46} {worst:>12.2?}", "the slowest step");

    // Before the first keystroke: what opening the picker prepares.
    let visits: Vec<Ranked> = (0..300)
        .map(|at| Ranked {
            path: paths[at * (FILES / 300)].to_string(),
            line: (at % 3 == 0).then_some(40),
            label: "function parse".into(),
            score: f64::from(u32::try_from(at % 7).unwrap_or(0)) + 1.0,
        })
        .collect();
    let open: Vec<OpenFile> = (0..20)
        .map(|at| OpenFile {
            path: paths[at * 1000].to_string(),
            visible: at < 2,
        })
        .collect();
    let opening = median(
        (0..SAMPLES)
            .map(|_| {
                let start = Instant::now();
                std::hint::black_box(boosts(&paths, &visits, &open));
                std::hint::black_box(recent_hits(&root, &paths, &visits, None, 30));
                start.elapsed()
            })
            .collect(),
    );
    println!(
        "{:<46} {opening:>12.2?}",
        "open: boosts and recent files of 300 visits"
    );
}
