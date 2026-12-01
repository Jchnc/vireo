//! Timing reports for the parts of a frame that need no window. Run with
//! `cargo test -p vireo-editor-view --release -- --ignored --nocapture
//! timing`.

use std::cell::Cell;
use std::fmt::Write as _;
use std::hint::black_box;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use vireo_editor_core::{Buffer, Edit, Editor, FindQuery};
use vireo_language::{FoldKind, FoldRange};

use crate::appearance::{Whitespace, whitespace_marks};
use crate::blocks::Blocks;
use crate::display::DisplayMap;
use crate::folds::Folds;
use crate::geometry::{expand_tabs, indent_columns};
use crate::inlays::{InlayHint, InlayKind, Inlays};
use crate::minimap::{Input, Metrics, Shape, Source, Tiles};
use crate::occurrences;
use crate::rows::{HiddenLines, RowMap};
use crate::sticky::{Scopes, parents, pins_by_kind};
use crate::syntax::SyntaxState;
use crate::wrap::breaks;

const SAMPLES: usize = 15;

/// Median of `SAMPLES` runs of `run`, each given a fresh `setup()`.
fn median<S>(mut setup: impl FnMut() -> S, mut run: impl FnMut(S)) -> Duration {
    let mut times: Vec<Duration> = (0..SAMPLES)
        .map(|_| {
            let state = setup();
            let start = Instant::now();
            run(state);
            start.elapsed()
        })
        .collect();
    times.sort();
    times[SAMPLES / 2]
}

fn report(label: &str, time: Duration) {
    println!("{label:<58} {time:>12.2?}");
}

fn code(lines: usize) -> String {
    let item = "fn compute(value: u32) -> u32 {\n    let doubled = value * 2;\n    if doubled > 10 {\n        return doubled;\n    }\n    value\n}\n\n";
    item.repeat(lines / 8 + 1)
}

/// A function range and the `if` inside it for every eight lines.
fn ranges(lines: usize) -> Vec<FoldRange> {
    (0..lines / 8)
        .flat_map(|item| {
            let start = item * 8;
            [
                FoldRange {
                    start,
                    end: start + 6,
                    kind: FoldKind::Other,
                },
                FoldRange {
                    start: start + 2,
                    end: start + 4,
                    kind: FoldKind::Other,
                },
            ]
        })
        .collect()
}

fn edit(buffer: &mut Buffer, at: impl IntoIterator<Item = usize>, text: &str) {
    buffer
        .edit(at.into_iter().map(|offset| Edit {
            range: offset..offset,
            text: text.to_owned(),
        }))
        .expect("valid edits");
}

/// `base` after typical edits: one character, a character on each of a
/// thousand lines, one line break and a thousand of them.
fn edit_cases(base: &Buffer) -> [(&'static str, Buffer); 4] {
    let edited = |offsets: Vec<usize>, text: &str| {
        let mut buffer = base.clone();
        edit(&mut buffer, offsets, text);
        buffer
    };
    let lines = |step: usize, count: usize| -> Vec<usize> {
        (0..count)
            .map(|i| base.rope().line_to_byte(i * step) + 4)
            .collect()
    };
    [
        ("1 character", edited(lines(1, 1), "x")),
        (
            "1,000 characters on 1,000 lines",
            edited(lines(90, 1000), "x"),
        ),
        (
            "1 line break",
            edited(
                lines(1, 1),
                "
",
            ),
        ),
        (
            "1,000 line breaks",
            edited(
                lines(90, 1000),
                "
",
            ),
        ),
    ]
}

#[test]
#[ignore = "timing report"]
fn timing_of_fold_sync() {
    let base = Buffer::new(&code(100_000));
    for (label, buffer) in &edit_cases(&base) {
        let time = median(
            || {
                let mut folds = Folds::default();
                folds.install(ranges(100_000), base.version(), &base, false);
                folds
            },
            |mut folds| {
                folds.sync(buffer);
                black_box(folds);
            },
        );
        report(&format!("fold sync of 25k ranges, {label}"), time);
    }
}

#[test]
#[ignore = "timing report"]
fn timing_of_inlay_sync() {
    let base = Buffer::new(&code(100_000));
    let hints = (0..10_000)
        .map(|i| InlayHint {
            offset: base.rope().line_to_byte(i * 10) + 30,
            label: ": u32".to_owned(),
            kind: InlayKind::Type,
            padding_left: false,
            padding_right: false,
        })
        .collect::<Vec<_>>();
    let mut inlays = Inlays::default();
    inlays.set(&base, base.version(), hints);
    for (label, buffer) in &edit_cases(&base) {
        let time = median(
            || inlays.clone(),
            |mut inlays| {
                inlays.sync(buffer);
                black_box(inlays);
            },
        );
        report(&format!("inlay sync of 10k hints, {label}"), time);
    }
}

#[test]
#[ignore = "timing report"]
fn timing_of_find() {
    let buffer = Buffer::new(&code(700_000));
    let editor = Editor::new(buffer.clone());
    println!("text of {} MB", buffer.len() >> 20);
    for (label, query) in [
        ("literal", find_query("return doubled;", false)),
        ("regular expression", find_query(r"value\s*\*\s*2\b", true)),
    ] {
        let matches = editor.find_all(&query).expect("valid").len();
        report(
            &format!("find all {matches} matches, {label}, as it ran on the UI thread"),
            median(|| (), |()| drop(black_box(editor.find_all(&query)))),
        );
        report(
            &format!("start a search, {label}: compile and snapshot the text"),
            median(
                || (),
                |()| {
                    black_box(query.finder().expect("valid"));
                    black_box(buffer.rope().clone());
                },
            ),
        );
        let finder = query.finder().expect("valid").expect("not empty");
        let rope = buffer.rope();
        let groups = Cell::new(0);
        let first = Cell::new(Duration::ZERO);
        let total = median(
            || (),
            |()| {
                let start = Instant::now();
                groups.set(0);
                finder.scan(rope, &AtomicBool::new(false), |_| {
                    if groups.replace(groups.get() + 1) == 0 {
                        first.set(start.elapsed());
                    }
                });
            },
        );
        report(
            &format!(
                "search in the background, {label}: first group of {} found after",
                groups.get()
            ),
            first.get(),
        );
        report(
            &format!("search in the background, {label}: all of them found after"),
            total,
        );
    }
}

fn find_query(text: &str, regex: bool) -> FindQuery {
    FindQuery {
        text: text.to_owned(),
        regex,
        case_sensitive: true,
        ..FindQuery::default()
    }
}

#[test]
#[ignore = "timing report"]
fn timing_of_row_map() {
    let buffer = Buffer::new(&code(200_000));
    let none = HiddenLines::default();
    let hints: Vec<InlayHint> = (0..20_000)
        .map(|i| InlayHint {
            offset: buffer.rope().line_to_byte(i * 10) + 30,
            label: ": u32".to_owned(),
            kind: InlayKind::Type,
            padding_left: false,
            padding_right: false,
        })
        .collect();
    let mut inlays = Inlays::default();
    inlays.set(&buffer, buffer.version(), hints);
    for (label, inlays) in [("without hints", Inlays::default()), ("20k hints", inlays)] {
        report(
            &format!("row map of 200k lines wrapped at 40, {label}"),
            median(RowMap::default, |mut map| {
                map.update(&buffer, Some(40), 4, &inlays, &none, &Blocks::default());
                black_box(map);
            }),
        );
        let mut map = RowMap::default();
        map.update(&buffer, Some(40), 4, &inlays, &none, &Blocks::default());
        for (what, text) in [("a one-character edit", "x"), ("a line break", "\n")] {
            let mut edited = buffer.clone();
            edit(&mut edited, [500], text);
            report(
                &format!("row map after {what}, {label}"),
                median(
                    || map.clone(),
                    |mut map| {
                        map.update(&edited, Some(40), 4, &inlays, &none, &Blocks::default());
                        black_box(map);
                    },
                ),
            );
        }
        report(
            &format!("row map unchanged, {label}"),
            median(
                || map.clone(),
                |mut map| {
                    map.update(&buffer, Some(40), 4, &inlays, &none, &Blocks::default());
                    black_box(map);
                },
            ),
        );
        let rows = map.total();
        report(
            &format!("row map: 100 line starts and 100 row lookups, {label}"),
            median(
                || (),
                |()| {
                    for step in 0..100 {
                        black_box(map.start_of(step * 1999));
                        black_box(map.locate(step * rows / 100));
                    }
                },
            ),
        );
    }
}

#[test]
#[ignore = "timing report"]
fn timing_of_wrap_and_display() {
    let line = "    let result = compute_something(first_argument, second_argument).map(|x| x + 1);\t// trailing note about it ".repeat(4);
    let hints: Vec<_> = {
        let buffer = Buffer::new(&line);
        let hints: Vec<InlayHint> = (0..8)
            .map(|i| InlayHint {
                offset: 20 + i * 40,
                label: ": Option<u32>".to_owned(),
                kind: InlayKind::Type,
                padding_left: true,
                padding_right: false,
            })
            .collect();
        let mut inlays = Inlays::default();
        inlays.set(&buffer, buffer.version(), hints);
        inlays.line(buffer.rope(), 0)
    };
    report(
        "wrap breaks of a 400-column line, 100 per row",
        median(
            || (),
            |()| drop(black_box(breaks(line.chars(), 4, 100, &[]))),
        ),
    );
    report(
        "wrap breaks of the same line with 8 hints",
        median(
            || (),
            |()| drop(black_box(breaks(line.chars(), 4, 100, &hints))),
        ),
    );
    report(
        "tab expansion and display map with 8 hints",
        median(
            || (),
            |()| {
                let (text, tabs) = expand_tabs(&line, 4);
                black_box(DisplayMap::new(text, tabs, &hints));
            },
        ),
    );
}

#[test]
#[ignore = "timing report"]
fn timing_of_sticky_and_marks() {
    let ranges = ranges(1_000_000);
    let parents = parents(&ranges);
    let scopes = Scopes::new(&ranges, &parents);
    let rows = RowMap::default();
    report(
        "sticky stack of 250k-range file, 5 headers",
        median(
            || (),
            |()| drop(black_box(scopes.stack(&rows, 600_000.0, 5, pins_by_kind))),
        ),
    );
    report(
        "parents of 250k ranges",
        median(|| (), |()| drop(black_box(crate::sticky::parents(&ranges)))),
    );

    let mut text = String::new();
    for _ in 0..30 {
        write!(text, "    let value = compute(alpha, beta);  \t").expect("string");
    }
    for mode in [Whitespace::Boundary, Whitespace::All] {
        report(
            &format!("whitespace marks of 60 viewport lines, {mode:?}"),
            median(
                || (),
                |()| {
                    for _ in 0..60 {
                        black_box(whitespace_marks(&text, mode, |_| false));
                    }
                },
            ),
        );
    }
    report(
        "indent columns of 60 viewport lines",
        median(
            || (),
            |()| {
                for _ in 0..60 {
                    black_box(indent_columns(text.chars(), 4));
                }
            },
        ),
    );
    let line = "    let value = compute(alpha, beta) + other_value(gamma);";
    let target = occurrences::target(line, 8..13, &[]).expect("a word");
    report(
        "occurrences of a word in 60 viewport lines",
        median(
            || (),
            |()| {
                for _ in 0..60 {
                    black_box(target.find_in(line, &[]).count());
                }
            },
        ),
    );
}

#[test]
#[ignore = "timing report"]
fn timing_of_minimap() {
    let shape = Shape {
        tab_width: 4,
        ..Shape::default()
    };
    let inlays = Inlays::default();
    let syntax = SyntaxState::default();
    let input = |rows: usize| Input {
        scale: 1,
        height: 900.0,
        rows,
        line_height: 20.0,
        scroll: 400.0 * 20.0,
        max_scroll: crate::geometry::count_f32(rows - 1) * 20.0,
        viewport: 900.0,
    };
    for lines in [100_000, 1_000_000] {
        let buffer = Buffer::new(&code(lines));
        let source = Source {
            buffer: &buffer,
            syntax: &syntax,
            inlays: &inlays,
        };
        let metrics = Metrics::new(input(lines));
        report(
            &format!("minimap metrics, {lines} rows"),
            median(
                || (),
                |()| {
                    black_box(Metrics::new(input(lines)));
                },
            ),
        );
        // The lines a minimap of 900 pixels draws: every one, or a sample of a huge file.
        let wanted: Vec<usize> = metrics
            .visible()
            .map(|cell| metrics.row_drawn(cell))
            .collect();
        report(
            &format!(
                "minimap blocks of {} lines of {lines}, no highlights",
                wanted.len()
            ),
            median(
                || {
                    let mut tiles = Tiles::default();
                    tiles.validate(&buffer, shape);
                    tiles
                },
                |mut tiles| tiles.fill(&wanted, &source),
            ),
        );
    }
    let base = Buffer::new(&code(100_000));
    for (label, edited) in edit_cases(&base) {
        report(
            &format!("minimap tiles after {label} in 100k lines"),
            median(
                || {
                    let mut tiles = Tiles::default();
                    tiles.validate(&base, shape);
                    let source = Source {
                        buffer: &base,
                        syntax: &syntax,
                        inlays: &inlays,
                    };
                    tiles.fill(&(0..100_000).collect::<Vec<_>>(), &source);
                    tiles
                },
                |mut tiles| {
                    tiles.validate(&edited, shape);
                    // Freeing 100k lines of blocks is not what is measured.
                    std::mem::forget(tiles);
                },
            ),
        );
    }
}
