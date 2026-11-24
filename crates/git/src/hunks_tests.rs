//! Tests of staging one hunk at a time in a real repository.

use std::fmt::Write as _;
use std::path::Path;

use crate::cli;
use crate::diff::{Hunk, hunks};
use crate::hunks::hunk_patch;
use crate::sandbox::Sandbox;

const FILE: &str = "dir/f g.txt";

/// `base` with the change of `hunk` alone, which is what staging it must leave in the index.
fn spliced(base: &str, current: &str, hunk: &Hunk) -> String {
    let old: Vec<&str> = base.split_inclusive('\n').collect();
    let new: Vec<&str> = current.split_inclusive('\n').collect();
    let (before, after) = (
        hunk.base_rows.start as usize..hunk.base_rows.end as usize,
        hunk.rows.start as usize..hunk.rows.end as usize,
    );
    [&old[..before.start], &new[after], &old[before.end..]]
        .concat()
        .concat()
}

fn in_index(sb: &Sandbox) -> String {
    sb.repo()
        .object_raw(format!(":{FILE}").into())
        .expect("index")
        .expect("file in the index")
}

fn numbered(count: usize) -> String {
    let mut text = String::new();
    for n in 1..=count {
        let _ = writeln!(text, "line {n}");
    }
    text
}

/// Commits `base`, then for each hunk of `current` stages only it into a fresh index, and checks
/// both that git accepts the patch and what the index ends up holding. `eol` is the file's.
fn stage_each(base: &str, current: &str, eol: &str) {
    let Some(sb) = Sandbox::new(true) else { return };
    let on_disk = |text: &str| text.replace('\n', eol);
    sb.commit_as(&[(FILE, &on_disk(base))], "base");
    let found = hunks(base, current);
    assert!(!found.is_empty(), "the case has no change");
    for hunk in &found {
        sb.git(&["reset", "-q"]);
        let patch = hunk_patch(FILE, base, current, hunk, eol);
        cli::run_checked(
            cli::Target::local(&sb.at(".")),
            &["apply", "--check", "--cached", "-"],
            Some(patch.as_bytes()),
            true,
        )
        .unwrap_or_else(|err| panic!("{err}\n{patch}"));

        let staged = sb
            .repo()
            .stage_hunk(&sb.at(FILE), current, &hunk.rows)
            .expect("stage");
        assert!(staged, "{hunk:?}");
        assert_eq!(
            in_index(&sb),
            on_disk(&spliced(base, current, hunk)),
            "{hunk:?}"
        );
    }
}

#[test]
fn each_hunk_of_a_file_stages_alone() {
    let base = numbered(30);
    let mut current = base.replace("line 3\n", "three\n");
    current = current.replace("line 12\n", "");
    current = current.replace("line 20\n", "line 20\nextra a\nextra b\n");
    stage_each(&base, &current, "\n");
}

#[test]
fn hunks_close_together_stage_alone() {
    let base = numbered(12);
    let current = base
        .replace("line 4\n", "four\n")
        .replace("line 7\n", "seven\n");
    stage_each(&base, &current, "\n");
}

#[test]
fn the_edges_of_a_file_stage() {
    let base = numbered(8);
    stage_each(&base, &format!("new top\n{base}new bottom\n"), "\n");
    stage_each(
        &base,
        &base.replace("line 1\n", "").replace("line 8\n", ""),
        "\n",
    );
    stage_each(&base, "", "\n");
}

#[test]
fn a_missing_final_newline_survives() {
    stage_each("a\nb\nc", "a\nb\nc\n", "\n");
    stage_each("a\nb\nc\n", "a\nb\nc", "\n");
    stage_each("a\nb\nc", "a\nB\nc", "\n");
    stage_each("a\nb\nc", "a\nb\nc\nd", "\n");
}

#[test]
fn windows_line_endings_survive() {
    let base = numbered(20);
    let current = base
        .replace("line 2\n", "two\n")
        .replace("line 15\n", "line 15\nmore\n");
    stage_each(&base, &current, "\r\n");
}

#[test]
fn a_new_file_is_staged_by_its_lines() {
    let Some(sb) = Sandbox::new(true) else { return };
    sb.commit_as(&[("other.txt", "x\n")], "base");
    sb.write(FILE, "a\nb\n");
    let current = "a\nb\n";
    let found = hunks("", current);
    let staged = sb
        .repo()
        .stage_hunk(&sb.at(FILE), current, &found[0].rows)
        .expect("stage");
    assert!(staged);
    assert_eq!(in_index(&sb), "a\nb\n");
}

#[test]
fn staging_adds_to_what_is_already_staged() {
    let Some(sb) = Sandbox::new(true) else { return };
    let base = numbered(30);
    sb.commit_as(&[(FILE, &base)], "base");
    // The first change is staged by hand, the second is still to come.
    let staged_first = base.replace("line 2\n", "two\n");
    sb.write(FILE, &staged_first);
    sb.git(&["add", FILE]);
    let current = staged_first.replace("line 25\n", "twenty-five\n");
    let found = hunks(&base, &current);
    assert_eq!(found.len(), 2);

    // Staging the first hunk again finds nothing left to do.
    let repo = sb.repo();
    assert!(
        !repo
            .stage_hunk(&sb.at(FILE), &current, &found[0].rows)
            .expect("stage")
    );
    assert!(
        repo.stage_hunk(&sb.at(FILE), &current, &found[1].rows)
            .expect("stage")
    );
    assert_eq!(in_index(&sb), current);
}

#[test]
fn a_hunk_split_by_staging_is_staged_whole() {
    let Some(sb) = Sandbox::new(true) else { return };
    let base = numbered(30);
    sb.commit_as(&[(FILE, &base)], "base");
    // One change of the file is half staged: of the three lines the editor changed, the first
    // is in the index.
    let half = base.replace("line 10\n", "ten\n");
    sb.write(FILE, &half);
    sb.git(&["add", FILE]);
    let current = base
        .replace("line 10\n", "ten\n")
        .replace("line 11\n", "eleven\n")
        .replace("line 12\n", "twelve\n");
    let found = hunks(&base, &current);
    assert_eq!(found.len(), 1);
    assert!(
        sb.repo()
            .stage_hunk(&sb.at(FILE), &current, &found[0].rows)
            .expect("stage")
    );
    assert_eq!(in_index(&sb), current);
}

#[test]
fn what_is_not_text_is_refused() {
    let Some(sb) = Sandbox::new(true) else { return };
    std::fs::write(sb.at("b.bin"), [0_u8, 1, 2, 0]).expect("write");
    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-q", "-m", "Binary"]);
    let rows = 0..1;
    assert!(
        sb.repo()
            .stage_hunk(Path::new("b.bin"), "x\n", &rows)
            .is_err()
    );
}
