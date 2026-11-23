//! Staging a single hunk: the patch that carries one change to the index.

use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

use crate::cli::run_checked;
use crate::diff::{Hunk, hunks};
use crate::error::GitError;
use crate::repository::Repository;

/// Unchanged lines a patch keeps around its change, as `git diff` does.
const CONTEXT: usize = 3;
/// Hunks staged for one request before giving up; a request covers a handful at most.
const MAX_ROUNDS: usize = 64;

impl Repository {
    /// Stages the changes the editor text `current` has in its lines `rows`, over what the index
    /// holds for `path`, leaving every other change of the file unstaged. Returns `false` when
    /// those lines already match the index.
    ///
    /// `current` uses `\n` line endings; they are converted to the index's. A file the index does
    /// not know yet is added as empty first, so its lines can be staged one hunk at a time.
    ///
    /// # Errors
    /// Fails when the path lies outside the working tree, the file is binary, or git rejects the
    /// patch, for instance because the index changed meanwhile.
    pub fn stage_hunk(
        &self,
        path: &Path,
        current: &str,
        rows: &Range<u32>,
    ) -> Result<bool, GitError> {
        let rela = self.pathspec_of(path)?;
        let mut staged = false;
        for _ in 0..MAX_ROUNDS {
            let raw = self.index_contents(&rela)?;
            let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
            let base = raw.replace("\r\n", "\n");
            let Some(hunk) = hunks(&base, current)
                .into_iter()
                .find(|hunk| touches(&hunk.rows, rows))
            else {
                break;
            };
            let diff = hunk_patch(&rela, &base, current, &hunk, eol);
            run_checked(
                self.workdir(),
                &["apply", "--cached", "--whitespace=nowarn", "-"],
                Some(diff.as_bytes()),
                false,
            )?;
            staged = true;
        }
        Ok(staged)
    }

    /// The text of `rela` in the index, line endings included. A file that is not there is added
    /// with no content, so patches have something to apply to.
    fn index_contents(&self, rela: &str) -> Result<String, GitError> {
        if let Some(text) = self.object_raw(format!(":{rela}").into())? {
            return Ok(text);
        }
        let listed = run_checked(
            self.workdir(),
            &["ls-files", "--cached", "-z", "--", rela],
            None,
            true,
        )?;
        if !listed.stdout.is_empty() {
            return Err(GitError::Backend(format!(
                "{rela} is binary or not valid UTF-8 and cannot be staged in parts"
            )));
        }
        run_checked(
            self.workdir(),
            &["add", "--intent-to-add", "--", rela],
            None,
            false,
        )?;
        Ok(String::new())
    }
}

/// Whether two row ranges share a row or a boundary, which is how a removal, an empty range at the
/// row below it, meets the lines around it.
fn touches(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.start <= b.end && b.start <= a.end
}

/// A unified diff that turns `base` into `base` with only `hunk` applied, for `git apply`. `path`
/// is relative to the working tree and `/`-separated; lines end in `eol` in the patch, as they do
/// in the file it is applied to.
pub(crate) fn hunk_patch(path: &str, base: &str, current: &str, hunk: &Hunk, eol: &str) -> String {
    let old: Vec<&str> = base.split_inclusive('\n').collect();
    let new: Vec<&str> = current.split_inclusive('\n').collect();
    let (before, after) = (span(&hunk.base_rows), span(&hunk.rows));
    let first = before.start.saturating_sub(CONTEXT);
    let last = (before.end + CONTEXT).min(old.len());

    let mut out = String::new();
    // Writing to a string cannot fail.
    let _ = writeln!(out, "--- {}", quote(&format!("a/{path}")));
    let _ = writeln!(out, "+++ {}", quote(&format!("b/{path}")));
    let _ = writeln!(
        out,
        "@@ -{} +{} @@",
        range_header(first, last - first),
        range_header(
            first,
            before.start - first + after.len() + (last - before.end)
        ),
    );
    for line in &old[first..before.start] {
        push_line(&mut out, ' ', line, eol);
    }
    for line in &old[before.clone()] {
        push_line(&mut out, '-', line, eol);
    }
    for line in &new[after] {
        push_line(&mut out, '+', line, eol);
    }
    for line in &old[before.end..last] {
        push_line(&mut out, ' ', line, eol);
    }
    out
}

fn span(rows: &Range<u32>) -> Range<usize> {
    rows.start as usize..rows.end as usize
}

/// `start,len` as a hunk header writes them: 1-based, except that an empty range names the line
/// before it.
fn range_header(start: usize, len: usize) -> String {
    let start = if len == 0 { start } else { start + 1 };
    format!("{start},{len}")
}

/// Adds `line` behind `marker`, ending in `eol`; a last line without a terminator is flagged.
fn push_line(out: &mut String, marker: char, line: &str, eol: &str) {
    out.push(marker);
    if let Some(content) = line.strip_suffix('\n') {
        out.push_str(content);
        out.push_str(eol);
    } else {
        out.push_str(line);
        out.push_str("\n\\ No newline at end of file\n");
    }
}

/// `name` as git writes a path in a patch header: quoted, with C escapes, when it holds anything
/// but plain printable ASCII.
fn quote(name: &str) -> String {
    let plain = name
        .bytes()
        .all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\');
    if plain {
        return name.to_owned();
    }
    let mut out = String::from("\"");
    for byte in name.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            0x20..0x7f => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\{byte:03o}");
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChangeKind;

    fn patch_of(base: &str, current: &str, index: usize, eol: &str) -> String {
        let found = hunks(base, current);
        hunk_patch("dir/f.txt", base, current, &found[index], eol)
    }

    #[test]
    fn a_change_in_the_middle_carries_three_lines_of_context() {
        let base = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let current = "1\n2\n3\n4\nfive\n6\n7\n8\n9\n10\n";
        assert_eq!(
            patch_of(base, current, 0, "\n"),
            "--- a/dir/f.txt\n+++ b/dir/f.txt\n@@ -2,7 +2,7 @@\n 2\n 3\n 4\n-5\n+five\n 6\n 7\n 8\n"
        );
    }

    #[test]
    fn only_the_chosen_hunk_is_in_the_patch() {
        let base = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
        let current = "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nK\nl\n";
        let first = patch_of(base, current, 0, "\n");
        let second = patch_of(base, current, 1, "\n");
        assert!(
            first.contains("-b\n+B\n") && !first.contains("+K"),
            "{first}"
        );
        assert!(
            second.contains("-k\n+K\n") && !second.contains("+B"),
            "{second}"
        );
        assert!(first.contains("@@ -1,5 +1,5 @@"), "{first}");
        assert!(second.contains("@@ -8,5 +8,5 @@"), "{second}");
    }

    #[test]
    fn an_empty_base_has_no_old_lines() {
        assert_eq!(
            patch_of("", "x\ny\n", 0, "\n"),
            "--- a/dir/f.txt\n+++ b/dir/f.txt\n@@ -0,0 +1,2 @@\n+x\n+y\n"
        );
    }

    #[test]
    fn removing_everything_has_no_new_lines() {
        assert_eq!(
            patch_of("x\ny\n", "", 0, "\n"),
            "--- a/dir/f.txt\n+++ b/dir/f.txt\n@@ -1,2 +0,0 @@\n-x\n-y\n"
        );
    }

    #[test]
    fn a_missing_final_newline_is_flagged_on_the_line_it_belongs_to() {
        let patch = patch_of("a\nb", "a\nb\n", 0, "\n");
        assert_eq!(
            patch,
            "--- a/dir/f.txt\n+++ b/dir/f.txt\n@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+b\n"
        );
    }

    #[test]
    fn lines_take_the_endings_of_the_file() {
        let patch = patch_of("a\nb\n", "a\nB\n", 0, "\r\n");
        assert!(patch.contains(" a\r\n-b\r\n+B\r\n"), "{patch:?}");
    }

    #[test]
    fn a_removal_is_anchored_by_its_context() {
        let found = hunks("a\nb\nc\n", "a\nc\n");
        assert_eq!(found[0].kind, ChangeKind::Deleted);
        let patch = hunk_patch("f", "a\nb\nc\n", "a\nc\n", &found[0], "\n");
        assert!(patch.contains("@@ -1,3 +1,2 @@\n a\n-b\n c\n"), "{patch}");
    }

    #[test]
    fn odd_paths_are_quoted_like_git_does() {
        assert_eq!(quote("a/plain name.txt"), "a/plain name.txt");
        assert_eq!(
            quote("a/d\u{e9}j\u{e0}.txt"),
            "\"a/d\\303\\251j\\303\\240.txt\""
        );
        assert_eq!(quote("a/q\"t\\x\ty"), "\"a/q\\\"t\\\\x\\ty\"");
    }

    #[test]
    fn row_ranges_touch_at_shared_boundaries() {
        assert!(touches(&(2..4), &(3..5)));
        assert!(touches(&(2..4), &(4..4)));
        assert!(touches(&(3..3), &(3..3)));
        assert!(!touches(&(2..4), &(5..6)));
        assert!(!touches(&(5..6), &(2..4)));
    }
}
