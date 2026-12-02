use std::borrow::Cow;
use std::collections::VecDeque;
use std::fs;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ropey::{Rope, RopeSlice};
use thiserror::Error;

use crate::history::{History, Step};
use crate::io::{self, LoadError, LoadedText, SaveError};
use crate::line_ending::LineEnding;
use crate::progress::ReadProgress;
use crate::stamp::{DiskFacts, DiskLook, DiskStamp};

/// A position in a buffer as a zero-based row and a byte column within that row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Point {
    /// Zero-based line index.
    pub row: usize,
    /// Byte offset from the start of the line.
    pub column: usize,
}

/// Replacement of a byte range with new text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Range to replace; empty for a pure insertion.
    pub range: Range<usize>,
    /// Replacement text; empty for a pure deletion.
    pub text: String,
}

/// One edit as it was applied, in the terms incremental parsers expect:
/// byte offsets and points before (`old_end`) and after (`new_end`) it.
///
/// Changes of one version are applied in order, each against the text left
/// by the previous one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextChange {
    /// Start of the replaced range.
    pub start: usize,
    /// End of the replaced range in the text before the change.
    pub old_end: usize,
    /// End of the inserted text in the text after the change.
    pub new_end: usize,
    /// `start` as a point.
    pub start_point: Point,
    /// `old_end` as a point in the text before the change.
    pub old_end_point: Point,
    /// `new_end` as a point in the text after the change.
    pub new_end_point: Point,
}

// Versions kept in the change log. Consumers further behind start over from
// the full text, which is always correct, just slower.
const CHANGE_LOG_LEN: usize = 256;

/// Reason a set of edits was rejected. The buffer is left unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EditError {
    /// A range is reversed or ends past the end of the buffer.
    #[error("range {start}..{end} is out of bounds for a buffer of {len} bytes")]
    OutOfBounds {
        /// Start of the offending range.
        start: usize,
        /// End of the offending range.
        end: usize,
        /// Buffer length in bytes.
        len: usize,
    },
    /// An offset falls inside a multi-byte character.
    #[error("offset {0} is not on a character boundary")]
    NotCharBoundary(usize),
    /// Two ranges share bytes.
    #[error("edit ranges {first:?} and {second:?} overlap")]
    Overlapping {
        /// The earlier of the two ranges.
        first: Range<usize>,
        /// The later of the two ranges.
        second: Range<usize>,
    },
    /// The buffer holds only the start of a file that is still being read; see
    /// [`Buffer::open_start`].
    #[error("the file is still being read")]
    StillLoading,
}

/// Text buffer with undo history and dirty tracking.
///
/// Content is stored with `\n` line breaks only; the on-disk line ending and
/// byte order mark are kept aside and restored by [`Buffer::save`].
#[derive(Debug, Clone)]
pub struct Buffer {
    rope: Rope,
    line_ending: LineEnding,
    bom: bool,
    history: History,
    version: u64,
    changes: VecDeque<(u64, Vec<TextChange>)>,
    /// What the disk held when the buffer last read or wrote its file.
    disk: Option<DiskStamp>,
    /// How far the rest of the file has been read, while the buffer holds only the start of it.
    partial: Option<Arc<ReadProgress>>,
}

impl Default for Buffer {
    fn default() -> Self {
        Self::from_rope(Rope::new(), LineEnding::native())
    }
}

impl Buffer {
    /// Creates a buffer from raw file text, detecting and normalizing its line endings.
    pub fn new(text: &str) -> Self {
        let line_ending = LineEnding::detect(text);
        Self::from_rope(Rope::from_str(&LineEnding::normalize(text)), line_ending)
    }

    /// Creates a buffer from text that already uses `\n` line breaks only.
    pub fn from_rope(rope: Rope, line_ending: LineEnding) -> Self {
        Self {
            rope,
            line_ending,
            bom: false,
            history: History::new(),
            version: 0,
            changes: VecDeque::new(),
            disk: None,
            partial: None,
        }
    }

    /// A buffer of the first `max_bytes` or so of the file at `path`, cut at a line break, so
    /// that its first screen can be shown before the whole file has been read. It refuses edits
    /// and cannot be saved, which would lose the rest; [`Buffer::replace_with`] it with the
    /// whole file once that is read, and the lines shown stay the lines of the file.
    ///
    /// [`Buffer::progress`] says how far that reading has got, as [`Buffer::open_observed`]
    /// reports it.
    pub fn open_start(path: &Path, max_bytes: usize) -> Result<Self, LoadError> {
        let loaded = io::load_preview(path, max_bytes)?;
        let total = fs::metadata(path).map_or(0, |metadata| metadata.len());
        Ok(Self {
            partial: Some(Arc::new(ReadProgress::new(total))),
            ..Self::from(loaded)
        })
    }

    /// Whether the buffer holds only the start of a file that is still being read.
    pub fn is_partial(&self) -> bool {
        self.partial.is_some()
    }

    /// How far the reading of the rest of the file has got, for a buffer that holds only the
    /// start of it; see [`Buffer::open_start`].
    pub fn progress(&self) -> Option<&Arc<ReadProgress>> {
        self.partial.as_ref()
    }

    /// Opens a file; see [`crate::load`] for the accepted formats.
    pub fn open(path: &Path) -> Result<Self, LoadError> {
        Self::open_noting(path, None)
    }

    /// Like [`Buffer::open`], noting in `progress` how much of the file has been read as it
    /// goes, for a reading that takes long enough to be watched.
    /// The reading stops when no one holds `progress` but the reader, which is when whatever
    /// showed the start of the file is gone.
    pub fn open_observed(path: &Path, progress: &Arc<ReadProgress>) -> Result<Self, LoadError> {
        Self::open_noting(path, Some(progress))
    }

    fn open_noting(path: &Path, progress: Option<&Arc<ReadProgress>>) -> Result<Self, LoadError> {
        // Looked at before the file is read: what changes while it is read
        // then reads as a change.
        let metadata = fs::metadata(path).ok();
        let loaded = match progress {
            Some(progress) => io::load_observed(path, progress),
            None => io::load(path),
        };
        let mut buffer = loaded.map(Self::from)?;
        buffer.disk = metadata.as_ref().map(|metadata| {
            DiskStamp::new(
                path,
                metadata.into(),
                &buffer.rope,
                buffer.line_ending,
                buffer.bom,
            )
        });
        Ok(buffer)
    }

    /// The file content as [`Buffer::save`] would write it, with the buffer's
    /// line ending and byte order mark.
    pub fn encode(&self) -> Vec<u8> {
        io::encode(&self.rope, self.line_ending, self.bom)
    }

    /// [`Buffer::encode`] as a job to run later or elsewhere. The text is
    /// shared, not copied, so taking the job is cheap however big the file
    /// is, and edits made after do not change what it returns.
    pub fn encoder(&self) -> impl FnOnce() -> Vec<u8> + Send + 'static + use<> {
        let (rope, line_ending, bom) = (self.rope.clone(), self.line_ending, self.bom);
        move || io::encode(&rope, line_ending, bom)
    }

    /// Writes the content atomically with the original line ending and byte
    /// order mark, then marks the buffer as saved.
    pub fn save(&mut self, path: &Path) -> Result<(), SaveError> {
        if self.is_partial() {
            return Err(SaveError::StillLoading {
                path: path.to_path_buf(),
            });
        }
        io::save(path, &self.rope, self.line_ending, self.bom)?;
        self.mark_saved();
        self.disk = fs::metadata(path).ok().map(|metadata| {
            DiskStamp::new(
                path,
                (&metadata).into(),
                &self.rope,
                self.line_ending,
                self.bom,
            )
        });
        Ok(())
    }

    /// Whether another program changed the file at `path` since this buffer
    /// read or wrote it, so that saving would replace what that program put
    /// there. A file that merely looks changed, because it was touched or
    /// rewritten with the same text, or that already holds the text the buffer
    /// would write, does not count.
    ///
    /// `false` for a buffer that did not read `path` or has not written it, such
    /// as one of a new file, and for a file that is gone or cannot be read.
    pub fn changed_on_disk(&mut self, path: &Path) -> bool {
        let Some(stamp) = self.disk.as_mut() else {
            return false;
        };
        stamp.changed(path, &self.rope, self.line_ending, self.bom)
    }

    /// Notes that the file at `path` holds the text of the buffer as it is,
    /// and that the disk said `facts` of it: for a file read or written
    /// through another file system than this machine's. `None` notes a file
    /// that is not there, which is to be created; that it is there when the
    /// buffer is saved is then a change, as it is for any other.
    pub fn note_disk(&mut self, path: &Path, facts: Option<DiskFacts>) {
        self.disk = Some(facts.map_or_else(
            || DiskStamp::absent(path),
            |facts| DiskStamp::new(path, facts, &self.rope, self.line_ending, self.bom),
        ));
    }

    /// Notes that the file the buffer read or wrote was renamed to `path`, so
    /// that what changes it there is told as it was under the old name.
    pub fn follow_rename(&mut self, path: &Path) {
        if let Some(stamp) = self.disk.as_mut() {
            stamp.follow(path);
        }
    }

    /// What `facts`, which a file system said of the file at `path`, tell of
    /// whether another program changed it since this buffer read or wrote it;
    /// `None` for a file that is not there. Only a [`DiskLook::Doubtful`] file
    /// needs reading, for [`Buffer::disk_judge`].
    pub fn disk_look(&self, path: &Path, facts: Option<DiskFacts>) -> DiskLook {
        self.disk
            .as_ref()
            .map_or(DiskLook::Unchanged, |stamp| stamp.look(path, facts))
    }

    /// Whether the file at `path`, which holds `bytes` and which the disk said
    /// `facts` of, was changed by another program: see [`Buffer::changed_on_disk`],
    /// which this is for files that are read some other way than from this
    /// machine's disk. The stamp is brought up to date when it was not.
    pub fn disk_judge(&mut self, path: &Path, facts: DiskFacts, bytes: &[u8]) -> bool {
        let Some(stamp) = self.disk.as_mut() else {
            return false;
        };
        stamp.judge(facts, bytes, path, &self.rope, self.line_ending, self.bom)
    }

    /// The underlying rope.
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Whether the buffer holds no text.
    pub fn is_empty(&self) -> bool {
        self.rope.len_bytes() == 0
    }

    /// Number of lines; a trailing `\n` starts a last empty line.
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// How many lines the text has, or, for the start of a file that is still being read, how
    /// many it is likely to have once all of it is here, taking the lines read to be as long as
    /// the ones to come. For sizing what depends on the count of lines, such as the width of the
    /// numbers beside them, so that it does not change when the rest of the file arrives.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "an estimate of a count of lines, which needs no more than its first digits"
    )]
    pub fn expected_line_count(&self) -> usize {
        let lines = self.line_count();
        match &self.partial {
            Some(progress) if !self.is_empty() => {
                let scale = progress.total() as f64 / self.rope.len_bytes() as f64;
                lines.max((lines as f64 * scale) as usize)
            }
            _ => lines,
        }
    }

    /// Line `row` including its trailing `\n`, if any.
    ///
    /// # Panics
    ///
    /// Panics if `row >= self.line_count()`.
    pub fn line(&self, row: usize) -> RopeSlice<'_> {
        self.rope.line(row)
    }

    /// Length in bytes of line `row` excluding its trailing `\n`.
    ///
    /// # Panics
    ///
    /// Panics if `row >= self.line_count()`.
    pub fn line_len(&self, row: usize) -> usize {
        let line = self.rope.line(row);
        let len = line.len_bytes();
        if len > 0 && line.byte(len - 1) == b'\n' {
            len - 1
        } else {
            len
        }
    }

    /// Converts a byte offset to a point; offsets past the end map to the end.
    pub fn offset_to_point(&self, offset: usize) -> Point {
        let offset = offset.min(self.len());
        let row = self.rope.byte_to_line(offset);
        Point {
            row,
            column: offset - self.rope.line_to_byte(row),
        }
    }

    /// Converts a point to a byte offset.
    ///
    /// A row past the last line maps to the last line, and a column past the
    /// end of its line maps to the line end.
    pub fn point_to_offset(&self, point: Point) -> usize {
        let row = point.row.min(self.line_count() - 1);
        self.rope.line_to_byte(row) + point.column.min(self.line_len(row))
    }

    /// Text in `range`.
    ///
    /// # Panics
    ///
    /// Panics if the range is out of bounds or not on character boundaries.
    pub fn slice(&self, range: Range<usize>) -> RopeSlice<'_> {
        self.rope.byte_slice(range)
    }

    /// Line ending restored on save.
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Sets the line ending restored on save; this is not an undoable change.
    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    /// Whether the file is written with a UTF-8 byte order mark.
    pub fn has_bom(&self) -> bool {
        self.bom
    }

    /// Sets whether the file is written with a UTF-8 byte order mark; this is
    /// not an undoable change.
    pub fn set_bom(&mut self, bom: bool) {
        self.bom = bom;
    }

    /// Replaces the whole content with `other`, as freshly loaded and
    /// saved, when it differs. Undo history is cleared.
    ///
    /// Returns whether anything changed. The version keeps increasing so
    /// observers see the reload as a change.
    pub fn replace_with(&mut self, other: Buffer) -> bool {
        if self.rope == other.rope && self.line_ending == other.line_ending && self.bom == other.bom
        {
            // The same text, but the file may have been written again, or have been all there
            // was to read.
            self.disk = other.disk;
            self.partial = None;
            return false;
        }
        let version = self.version + 1;
        *self = other;
        self.version = version;
        self.changes.clear();
        true
    }

    /// Counter that increases on every change, including undo and redo.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The changes that turned the text at `version` into the current text,
    /// in order, or `None` when they are no longer known (too old, or the
    /// content was replaced wholesale) and the text must be taken anew.
    pub fn changes_since(&self, version: u64) -> Option<Vec<TextChange>> {
        if version == self.version {
            return Some(Vec::new());
        }
        let oldest = self.changes.front()?.0;
        if version + 1 < oldest || version > self.version {
            return None;
        }
        Some(
            self.changes
                .iter()
                .filter(|(at, _)| *at > version)
                .flat_map(|(_, changes)| changes.iter().copied())
                .collect(),
        )
    }

    fn log_changes(&mut self, changes: Vec<TextChange>) {
        if self.changes.len() == CHANGE_LOG_LEN {
            self.changes.pop_front();
        }
        self.changes.push_back((self.version, changes));
    }

    /// Applies `edits` as one atomic change.
    ///
    /// Ranges refer to the text before the change, must lie on character
    /// boundaries and must not overlap (touching is fine). Inserted text is
    /// normalized to `\n`. Returns the ranges of the inserted texts in the new
    /// text, in ascending document order.
    pub fn edit(
        &mut self,
        edits: impl IntoIterator<Item = Edit>,
    ) -> Result<Vec<Range<usize>>, EditError> {
        self.edit_at(edits, Instant::now())
    }

    /// Like [`Buffer::edit`], but the change joins the last undo step rather than starting one,
    /// so undoing reverts it along with that step. For work that follows an edit closely, such as
    /// formatting what was pasted.
    pub fn edit_joined(
        &mut self,
        edits: impl IntoIterator<Item = Edit>,
    ) -> Result<Vec<Range<usize>>, EditError> {
        self.edit_grouped(edits, Instant::now(), true)
    }

    pub(crate) fn edit_at(
        &mut self,
        edits: impl IntoIterator<Item = Edit>,
        now: Instant,
    ) -> Result<Vec<Range<usize>>, EditError> {
        self.edit_grouped(edits, now, false)
    }

    fn edit_grouped(
        &mut self,
        edits: impl IntoIterator<Item = Edit>,
        now: Instant,
        joined: bool,
    ) -> Result<Vec<Range<usize>>, EditError> {
        if self.is_partial() {
            return Err(EditError::StillLoading);
        }
        let mut edits: Vec<Edit> = edits.into_iter().collect();
        for edit in &mut edits {
            if let Cow::Owned(text) = LineEnding::normalize(&edit.text) {
                edit.text = text;
            }
        }
        // Stable, with empty ranges first, so insertions at one spot keep call order.
        edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
        self.validate(&edits)?;
        let mut changes = Vec::new();
        let (ranges, inverse) = apply(&mut self.rope, &edits, &mut changes);
        if !changes.is_empty() {
            if joined {
                self.history.record_joined(inverse, now);
            } else {
                self.history.record(inverse, now);
            }
            self.version += 1;
            self.log_changes(changes);
        }
        Ok(ranges)
    }

    fn validate(&self, sorted: &[Edit]) -> Result<(), EditError> {
        let len = self.len();
        for edit in sorted {
            let Range { start, end } = edit.range;
            if start > end || end > len {
                return Err(EditError::OutOfBounds { start, end, len });
            }
            for offset in [start, end] {
                if offset < len && self.rope.byte(offset) & 0xC0 == 0x80 {
                    return Err(EditError::NotCharBoundary(offset));
                }
            }
        }
        for pair in sorted.windows(2) {
            if pair[0].range.end > pair[1].range.start {
                return Err(EditError::Overlapping {
                    first: pair[0].range.clone(),
                    second: pair[1].range.clone(),
                });
            }
        }
        Ok(())
    }

    /// Reverts the latest undo step.
    ///
    /// Returns the ranges the revert touched, in the new text, for placing
    /// cursors; or `None` when there is nothing to undo.
    pub fn undo(&mut self) -> Option<Vec<Range<usize>>> {
        let step = self.history.take_undo()?;
        let (inverse, ranges) = self.apply_step(&step);
        self.history.push_redo(inverse);
        Some(ranges)
    }

    /// Re-applies the latest undone step; counterpart of [`Buffer::undo`].
    pub fn redo(&mut self) -> Option<Vec<Range<usize>>> {
        let step = self.history.take_redo()?;
        let (inverse, ranges) = self.apply_step(&step);
        self.history.push_undo(inverse);
        Some(ranges)
    }

    fn apply_step(&mut self, step: &Step) -> (Step, Vec<Range<usize>>) {
        let mut inverse = Step::default();
        let mut ranges = Vec::new();
        let mut changes = Vec::new();
        for change in step.changes.iter().rev() {
            let (applied, undone) = apply(&mut self.rope, change, &mut changes);
            ranges = applied;
            inverse.changes.push(undone);
        }
        self.version += 1;
        self.log_changes(changes);
        (inverse, ranges)
    }

    /// Number of steps [`Buffer::undo`] can revert. It grows by one when an
    /// edit starts a new step and stays put when an edit joins the open group.
    pub fn undo_depth(&self) -> usize {
        self.history.undo_depth()
    }

    /// Whether [`Buffer::undo`] has anything to revert.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Whether [`Buffer::redo`] has anything to re-apply.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Ends the current undo group so the next edit starts a new step.
    pub fn break_undo_group(&mut self) {
        self.history.break_group();
    }

    /// Sets how close in time consecutive edits must be to share an undo step.
    pub fn set_group_interval(&mut self, interval: Duration) {
        self.history.set_interval(interval);
    }

    /// Remembers the current content as the saved state.
    pub fn mark_saved(&mut self) {
        self.history.mark_saved();
    }

    /// Forgets the saved state, so the buffer reads as dirty until the next
    /// [`Buffer::mark_saved`].
    ///
    /// For asynchronous saves that marked the buffer saved up front and then
    /// failed.
    pub fn mark_unsaved(&mut self) {
        self.history.mark_unsaved();
    }

    /// Whether the content differs from the state at the last [`Buffer::mark_saved`].
    ///
    /// Undoing back to the saved state makes the buffer clean again.
    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty()
    }
}

impl From<LoadedText> for Buffer {
    fn from(loaded: LoadedText) -> Self {
        Self {
            bom: loaded.bom,
            ..Self::from_rope(loaded.rope, loaded.line_ending)
        }
    }
}

/// Applies validated, ascending, non-overlapping edits.
///
/// Returns the inserted ranges in the new text and the edits that revert the change.
fn point_at(rope: &Rope, offset: usize) -> Point {
    let row = rope.byte_to_line(offset);
    Point {
        row,
        column: offset - rope.line_to_byte(row),
    }
}

fn apply(
    rope: &mut Rope,
    edits: &[Edit],
    changes: &mut Vec<TextChange>,
) -> (Vec<Range<usize>>, Vec<Edit>) {
    let mut ranges = Vec::with_capacity(edits.len());
    let mut inverse = Vec::with_capacity(edits.len());
    let mut removed = 0;
    let mut added = 0;
    for edit in edits {
        let start = edit.range.start - removed + added;
        let end = start + edit.text.len();
        ranges.push(start..end);
        inverse.push(Edit {
            range: start..end,
            text: rope.byte_slice(edit.range.clone()).to_string(),
        });
        removed += edit.range.len();
        added += edit.text.len();
    }
    // Back to front so earlier offsets stay valid.
    for edit in edits.iter().rev() {
        if edit.range.is_empty() && edit.text.is_empty() {
            continue;
        }
        let start_point = point_at(rope, edit.range.start);
        let old_end_point = point_at(rope, edit.range.end);
        let start = rope.byte_to_char(edit.range.start);
        let end = rope.byte_to_char(edit.range.end);
        if start < end {
            rope.remove(start..end);
        }
        if !edit.text.is_empty() {
            rope.insert(start, &edit.text);
        }
        let new_end = edit.range.start + edit.text.len();
        changes.push(TextChange {
            start: edit.range.start,
            old_end: edit.range.end,
            new_end,
            start_point,
            old_end_point,
            new_end_point: point_at(rope, new_end),
        });
    }
    (ranges, inverse)
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn changes_since_replays_edits_in_order() {
        let mut buffer = Buffer::from_rope(Rope::from_str("ab\ncd"), LineEnding::Lf);
        let start = buffer.version();
        // Applied back to front: the later range first, so offsets hold.
        buffer.edit([ins(0, "x"), rep(3..4, "\n")]).expect("valid");
        assert_eq!(buffer.rope().to_string(), "xab\n\nd");
        let changes = buffer.changes_since(start).expect("logged");
        assert_eq!(changes.len(), 2);
        assert_eq!(
            (changes[0].start, changes[0].old_end, changes[0].new_end),
            (3, 4, 4)
        );
        assert_eq!(changes[0].old_end_point, Point { row: 1, column: 1 });
        assert_eq!(changes[0].new_end_point, Point { row: 2, column: 0 });
        assert_eq!(
            (changes[1].start, changes[1].old_end, changes[1].new_end),
            (0, 0, 1)
        );

        let middle = buffer.version();
        buffer.undo();
        assert_eq!(buffer.changes_since(middle).expect("logged").len(), 2);
        assert_eq!(buffer.changes_since(start).expect("logged").len(), 4);
        assert_eq!(buffer.changes_since(buffer.version()), Some(Vec::new()));
    }

    #[test]
    fn changes_since_gives_up_when_history_is_gone() {
        let mut buffer = Buffer::default();
        for _ in 0..CHANGE_LOG_LEN + 2 {
            let len = buffer.len();
            buffer.edit([ins(len, "a")]).expect("valid");
        }
        assert!(buffer.changes_since(0).is_none());
        let recent = buffer.version() - 3;
        assert_eq!(buffer.changes_since(recent).expect("logged").len(), 3);

        let mut replaced = buffer.clone();
        let version = replaced.version();
        assert!(replaced.replace_with(Buffer::default()));
        assert!(replaced.changes_since(version).is_none());
    }

    fn ins(at: usize, text: &str) -> Edit {
        Edit {
            range: at..at,
            text: text.to_owned(),
        }
    }

    fn rep(range: Range<usize>, text: &str) -> Edit {
        Edit {
            range,
            text: text.to_owned(),
        }
    }

    fn text(buffer: &Buffer) -> String {
        buffer.rope().to_string()
    }

    #[test]
    fn rejects_out_of_bounds() {
        let mut buffer = Buffer::new("abc");
        assert_eq!(
            buffer.edit([rep(2..9, "")]),
            Err(EditError::OutOfBounds {
                start: 2,
                end: 9,
                len: 3
            })
        );
        #[allow(clippy::reversed_empty_ranges)]
        let reversed = rep(2..1, "");
        assert!(matches!(
            buffer.edit([reversed]),
            Err(EditError::OutOfBounds { .. })
        ));
        assert_eq!(text(&buffer), "abc");
        assert_eq!(buffer.version(), 0);
    }

    #[test]
    fn rejects_offsets_inside_characters() {
        let mut buffer = Buffer::new("aé");
        assert_eq!(
            buffer.edit([ins(2, "x")]),
            Err(EditError::NotCharBoundary(2))
        );
        assert_eq!(
            buffer.edit([rep(0..2, "")]),
            Err(EditError::NotCharBoundary(2))
        );
        assert_eq!(text(&buffer), "aé");
    }

    #[test]
    fn rejects_overlap_and_changes_nothing() {
        let mut buffer = Buffer::new("abcdef");
        let result = buffer.edit([rep(0..3, "x"), rep(2..4, "y")]);
        assert_eq!(
            result,
            Err(EditError::Overlapping {
                first: 0..3,
                second: 2..4
            })
        );
        assert!(buffer.edit([rep(1..4, "x"), ins(2, "y")]).is_err());
        assert_eq!(text(&buffer), "abcdef");
        assert!(!buffer.can_undo());
    }

    #[test]
    fn invalid_edit_among_valid_ones_changes_nothing() {
        let mut buffer = Buffer::new("abc");
        assert!(buffer.edit([ins(0, "x"), ins(10, "y")]).is_err());
        assert_eq!(text(&buffer), "abc");
    }

    #[test]
    fn adjacent_edits_are_allowed() {
        let mut buffer = Buffer::new("abcd");
        let ranges = buffer.edit([rep(0..2, "X"), rep(2..4, "Y")]).unwrap();
        assert_eq!(text(&buffer), "XY");
        assert_eq!(ranges, vec![0..1, 1..2]);
    }

    #[test]
    fn multi_edit_ranges_use_post_edit_coordinates() {
        let mut buffer = Buffer::new("hello world");
        let ranges = buffer
            .edit([ins(11, "!!"), ins(0, ">> "), rep(5..6, "_")])
            .unwrap();
        assert_eq!(text(&buffer), ">> hello_world!!");
        assert_eq!(ranges, vec![0..3, 8..9, 14..16]);
        assert_eq!(buffer.slice(ranges[2].clone()).to_string(), "!!");
    }

    #[test]
    fn inserts_at_one_offset_keep_call_order() {
        let mut buffer = Buffer::new("ab");
        buffer.edit([ins(1, "x"), ins(1, "y")]).unwrap();
        assert_eq!(text(&buffer), "axyb");
    }

    #[test]
    fn deletion_shrinks_following_ranges() {
        let mut buffer = Buffer::new("abcdef");
        let ranges = buffer.edit([rep(0..3, ""), ins(5, "Z")]).unwrap();
        assert_eq!(text(&buffer), "deZf");
        assert_eq!(ranges, vec![0..0, 2..3]);
    }

    #[test]
    fn inserted_text_is_normalized() {
        let mut buffer = Buffer::new("");
        let ranges = buffer.edit([ins(0, "a\r\nb\rc")]).unwrap();
        assert_eq!(text(&buffer), "a\nb\nc");
        assert_eq!(ranges, vec![0..5]);
    }

    #[test]
    fn no_op_edit_is_not_a_change() {
        let mut buffer = Buffer::new("abc");
        buffer.edit([ins(1, "")]).unwrap();
        buffer.edit([]).unwrap();
        assert_eq!(buffer.version(), 0);
        assert!(!buffer.can_undo());
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn version_grows_on_edit_undo_and_redo() {
        let mut buffer = Buffer::new("");
        buffer.edit([ins(0, "a")]).unwrap();
        assert_eq!(buffer.version(), 1);
        buffer.undo();
        assert_eq!(buffer.version(), 2);
        buffer.redo();
        assert_eq!(buffer.version(), 3);
    }

    #[test]
    fn undo_and_redo_round_trip() {
        let mut buffer = Buffer::new("one two");
        let t0 = Instant::now();
        buffer.edit_at([rep(0..3, "1"), ins(7, "!")], t0).unwrap();
        assert_eq!(text(&buffer), "1 two!");
        assert_eq!(buffer.undo(), Some(vec![0..3, 7..7]));
        assert_eq!(text(&buffer), "one two");
        assert!(buffer.can_redo());
        assert_eq!(buffer.redo(), Some(vec![0..1, 5..6]));
        assert_eq!(text(&buffer), "1 two!");
        assert!(!buffer.can_redo());
    }

    #[test]
    fn undo_and_redo_on_empty_history() {
        let mut buffer = Buffer::new("x");
        assert_eq!(buffer.undo(), None);
        assert_eq!(buffer.redo(), None);
    }

    #[test]
    fn edits_close_in_time_share_a_step() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer
            .edit_at([ins(1, "b")], t0 + Duration::from_millis(300))
            .unwrap();
        buffer
            .edit_at([ins(2, "c")], t0 + Duration::from_millis(500))
            .unwrap();
        buffer.undo();
        assert_eq!(text(&buffer), "");
        assert!(!buffer.can_undo());
    }

    #[test]
    fn edits_far_apart_in_time_get_separate_steps() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer
            .edit_at([ins(1, "b")], t0 + Duration::from_millis(301))
            .unwrap();
        buffer.undo();
        assert_eq!(text(&buffer), "a");
        buffer.undo();
        assert_eq!(text(&buffer), "");
    }

    #[test]
    fn group_interval_is_configurable() {
        let mut buffer = Buffer::new("");
        buffer.set_group_interval(Duration::from_secs(5));
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer
            .edit_at([ins(1, "b")], t0 + Duration::from_secs(4))
            .unwrap();
        buffer.undo();
        assert_eq!(text(&buffer), "");
    }

    #[test]
    fn break_undo_group_splits_steps() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer.break_undo_group();
        buffer.edit_at([ins(1, "b")], t0).unwrap();
        buffer.edit_at([ins(2, "c")], t0).unwrap();
        buffer.undo();
        assert_eq!(text(&buffer), "a");
    }

    #[test]
    fn grouped_changes_undo_and_redo_in_order() {
        let mut buffer = Buffer::new("xyz");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "ab")], t0).unwrap();
        buffer.edit_at([rep(1..4, "Q")], t0).unwrap();
        buffer.edit_at([ins(0, "<")], t0).unwrap();
        let after = text(&buffer);
        buffer.undo();
        assert_eq!(text(&buffer), "xyz");
        buffer.redo();
        assert_eq!(text(&buffer), after);
    }

    #[test]
    fn undo_and_redo_do_not_merge_with_new_edits() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer.break_undo_group();
        buffer.edit_at([ins(1, "b")], t0).unwrap();
        buffer.undo();
        buffer.redo();
        buffer.edit_at([ins(2, "c")], t0).unwrap();
        buffer.undo();
        assert_eq!(text(&buffer), "ab");
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer.undo();
        assert!(buffer.can_redo());
        buffer.edit_at([ins(0, "b")], t0).unwrap();
        assert!(!buffer.can_redo());
        assert_eq!(buffer.redo(), None);
        assert_eq!(text(&buffer), "b");
    }

    #[test]
    fn dirty_tracking_follows_history() {
        let mut buffer = Buffer::new("a");
        let t0 = Instant::now();
        assert!(!buffer.is_dirty());
        buffer.edit_at([ins(1, "b")], t0).unwrap();
        assert!(buffer.is_dirty());
        buffer.mark_saved();
        assert!(!buffer.is_dirty());
        buffer.edit_at([ins(2, "c")], t0).unwrap();
        assert!(buffer.is_dirty());
        buffer.undo();
        assert!(!buffer.is_dirty());
        buffer.undo();
        assert!(buffer.is_dirty());
        buffer.redo();
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn mark_unsaved_makes_a_clean_buffer_dirty_until_saved_again() {
        let mut buffer = Buffer::new("a");
        buffer.mark_saved();
        assert!(!buffer.is_dirty());
        buffer.mark_unsaved();
        assert!(buffer.is_dirty());
        buffer.mark_saved();
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn encode_applies_line_ending_and_bom() {
        let mut buffer =
            Buffer::from(crate::decode(b"\xEF\xBB\xBFa\r\nb", Path::new("f")).unwrap());
        assert_eq!(buffer.encode(), b"\xEF\xBB\xBFa\r\nb");
        buffer.set_line_ending(LineEnding::Lf);
        assert_eq!(buffer.encode(), b"\xEF\xBB\xBFa\nb");
    }

    #[test]
    fn the_byte_order_mark_can_be_added_and_dropped() {
        let mut buffer = Buffer::from(crate::decode(b"a\r\nb", Path::new("f")).unwrap());
        assert!(!buffer.has_bom());
        buffer.set_bom(true);
        assert!(buffer.has_bom());
        assert_eq!(buffer.encode(), b"\xEF\xBB\xBFa\r\nb");
        buffer.set_bom(false);
        assert_eq!(buffer.encode(), b"a\r\nb");
    }

    #[test]
    fn an_encoder_returns_the_text_as_it_was_taken() {
        let mut buffer =
            Buffer::from(crate::decode(b"\xEF\xBB\xBFa\r\nb", Path::new("f")).unwrap());
        let encoder = buffer.encoder();
        buffer.edit_at([ins(0, "x")], Instant::now()).unwrap();
        assert_eq!(encoder(), b"\xEF\xBB\xBFa\r\nb");
        assert_eq!(buffer.encode(), b"\xEF\xBB\xBFxa\r\nb");
    }

    #[test]
    fn saving_closes_the_undo_group() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer.mark_saved();
        buffer.edit_at([ins(1, "b")], t0).unwrap();
        assert!(buffer.is_dirty());
        buffer.undo();
        assert!(!buffer.is_dirty());
        assert_eq!(text(&buffer), "a");
    }

    #[test]
    fn saved_state_in_discarded_redo_branch_stays_dirty() {
        let mut buffer = Buffer::new("");
        let t0 = Instant::now();
        buffer.edit_at([ins(0, "a")], t0).unwrap();
        buffer.break_undo_group();
        buffer.edit_at([ins(1, "b")], t0).unwrap();
        buffer.mark_saved();
        buffer.undo();
        buffer.edit_at([ins(1, "c")], t0).unwrap();
        assert!(buffer.is_dirty());
        buffer.undo();
        assert!(buffer.is_dirty());
        buffer.undo();
        assert!(buffer.is_dirty());
    }

    #[test]
    fn crlf_is_normalized_and_restored() {
        let mut buffer = Buffer::new("a\r\nb\r\n");
        assert_eq!(buffer.line_ending(), LineEnding::CrLf);
        assert_eq!(text(&buffer), "a\nb\n");
        buffer.edit([ins(1, "\r\nx")]).unwrap();
        assert_eq!(text(&buffer), "a\nx\nb\n");
        assert_eq!(saved(&mut buffer), b"a\r\nx\r\nb\r\n");
        buffer.set_line_ending(LineEnding::Lf);
        assert_eq!(saved(&mut buffer), b"a\nx\nb\n");
    }

    #[test]
    fn save_restores_line_endings_across_chunks() {
        let source = "line\r\n".repeat(5000);
        let mut buffer = Buffer::new(&source);
        assert_eq!(saved(&mut buffer), source.as_bytes());
    }

    #[test]
    fn open_and_save_keep_bom_and_mark_clean() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bom.txt");
        fs::write(&path, b"\xEF\xBB\xBFhi\r\n").unwrap();
        let mut buffer = Buffer::open(&path).unwrap();
        assert_eq!(text(&buffer), "hi\n");
        buffer.edit([ins(2, "!")]).unwrap();
        assert!(buffer.is_dirty());
        buffer.save(&path).unwrap();
        assert!(!buffer.is_dirty());
        assert_eq!(fs::read(&path).unwrap(), b"\xEF\xBB\xBFhi!\r\n");
    }

    /// A file of `lines` numbered lines, for the tests of reading the start of one.
    fn numbered_file(lines: usize) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("numbered.txt");
        let mut text = String::new();
        for n in 0..lines {
            writeln!(text, "line {n}").unwrap();
        }
        fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn the_start_of_a_file_is_cut_at_a_line_and_refuses_edits_and_saves() {
        let (_dir, path) = numbered_file(1000);
        let mut start = Buffer::open_start(&path, 100).unwrap();
        assert!(start.is_partial());
        let shown = text(&start);
        assert!(shown.len() <= 100 && shown.ends_with('\n'), "{shown:?}");
        assert!(fs::read_to_string(&path).unwrap().starts_with(&shown));
        let before = start.version();
        assert_eq!(start.edit([ins(0, "x")]), Err(EditError::StillLoading));
        assert_eq!(start.version(), before);
        assert_eq!(text(&start), shown, "the text is untouched");
        assert!(matches!(
            start.save(&path),
            Err(SaveError::StillLoading { .. })
        ));
        // The file on disk was not overwritten with its start.
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1000);
    }

    #[test]
    fn the_whole_file_takes_the_place_of_its_start_and_can_be_edited() {
        let (_dir, path) = numbered_file(1000);
        let mut buffer = Buffer::open_start(&path, 100).unwrap();
        assert!(buffer.replace_with(Buffer::open(&path).unwrap()));
        assert!(!buffer.is_partial());
        assert_eq!(buffer.line_count(), 1001);
        assert!(!buffer.is_dirty());
        buffer.edit([ins(0, "x")]).unwrap();
        buffer.save(&path).unwrap();
        assert!(fs::read_to_string(&path).unwrap().starts_with("xline 0\n"));
    }

    #[test]
    fn a_file_that_was_all_there_was_stops_being_partial_when_read_again() {
        let (_dir, path) = numbered_file(3);
        let mut buffer = Buffer::open_start(&path, 1 << 20).unwrap();
        assert!(buffer.is_partial());
        assert!(!buffer.replace_with(Buffer::open(&path).unwrap()));
        assert!(!buffer.is_partial());
        buffer.edit([ins(0, "x")]).unwrap();
    }

    #[test]
    fn the_progress_of_reading_the_rest_is_the_size_of_the_file_and_what_was_read() {
        let (_dir, path) = numbered_file(1000);
        let size = fs::metadata(&path).unwrap().len();
        let mut buffer = Buffer::open_start(&path, 100).unwrap();
        let progress = Arc::clone(buffer.progress().expect("a start of a file has progress"));
        assert_eq!((progress.total(), progress.read()), (size, 0));
        let whole = Buffer::open_observed(&path, &progress).unwrap();
        assert_eq!(progress.read(), size);
        assert!(
            whole.progress().is_none(),
            "the whole file is not in progress"
        );
        buffer.replace_with(whole);
        assert!(buffer.progress().is_none());
    }

    #[test]
    fn the_start_of_a_file_counts_the_lines_the_whole_of_it_is_likely_to_have() {
        let (_dir, path) = numbered_file(5000);
        let start = Buffer::open_start(&path, 400).unwrap();
        assert!(start.line_count() < 100);
        let expected = start.expected_line_count();
        // The lines grow longer with their numbers, so the guess is a little over: what matters
        // is the digits it has.
        assert!((4500..=6500).contains(&expected), "{expected}");
        let whole = Buffer::open(&path).unwrap();
        assert_eq!(whole.expected_line_count(), whole.line_count());
        assert_eq!(Buffer::new("a\nb").expected_line_count(), 2);
    }

    fn saved(buffer: &mut Buffer) -> Vec<u8> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.txt");
        buffer.save(&path).unwrap();
        fs::read(&path).unwrap()
    }

    #[test]
    fn default_buffer_is_empty() {
        let buffer = Buffer::default();
        assert!(buffer.is_empty());
        assert_eq!(buffer.line_count(), 1);
        assert_eq!(buffer.line_ending(), LineEnding::native());
    }

    #[test]
    fn line_queries() {
        let buffer = Buffer::new("ab\n\nécd\n");
        assert_eq!(buffer.line_count(), 4);
        assert_eq!(buffer.line(0).to_string(), "ab\n");
        assert_eq!(buffer.line_len(0), 2);
        assert_eq!(buffer.line_len(1), 0);
        assert_eq!(buffer.line_len(2), 4);
        assert_eq!(buffer.line_len(3), 0);
        assert_eq!(buffer.len(), 9);
    }

    #[test]
    fn point_conversions_with_multibyte_text() {
        let buffer = Buffer::new("ab\n\nécd\n");
        assert_eq!(buffer.offset_to_point(0), Point { row: 0, column: 0 });
        assert_eq!(buffer.offset_to_point(2), Point { row: 0, column: 2 });
        assert_eq!(buffer.offset_to_point(3), Point { row: 1, column: 0 });
        assert_eq!(buffer.offset_to_point(6), Point { row: 2, column: 2 });
        assert_eq!(buffer.offset_to_point(9), Point { row: 3, column: 0 });
        assert_eq!(buffer.point_to_offset(Point { row: 2, column: 2 }), 6);
        for offset in [0, 2, 3, 4, 6, 8, 9] {
            let point = buffer.offset_to_point(offset);
            assert_eq!(buffer.point_to_offset(point), offset);
        }
    }

    #[test]
    fn point_conversions_clamp() {
        let buffer = Buffer::new("ab\ncd");
        assert_eq!(buffer.point_to_offset(Point { row: 0, column: 99 }), 2);
        assert_eq!(buffer.point_to_offset(Point { row: 9, column: 1 }), 4);
        assert_eq!(buffer.point_to_offset(Point { row: 9, column: 99 }), 5);
        assert_eq!(buffer.offset_to_point(99), Point { row: 1, column: 2 });
    }

    fn arb_text() -> impl Strategy<Value = String> {
        proptest::collection::vec(
            prop_oneof![
                Just("a"),
                Just("b"),
                Just("é"),
                Just("日"),
                Just("😀"),
                Just("\n"),
            ],
            0..12,
        )
        .prop_map(|parts| parts.concat())
    }

    type RawEdits = (Vec<u16>, Vec<String>);

    fn arb_raw_edits() -> impl Strategy<Value = RawEdits> {
        (
            proptest::collection::vec(any::<u16>(), 0..8),
            proptest::collection::vec(arb_text(), 4),
        )
    }

    // Snaps raw numbers to char boundaries of `model`, sorts them and pairs
    // them up so the resulting ranges are valid and non-overlapping.
    fn build_edits(model: &str, (raw, texts): RawEdits) -> Vec<Edit> {
        let boundaries: Vec<usize> = model
            .char_indices()
            .map(|(index, _)| index)
            .chain([model.len()])
            .collect();
        let mut offsets: Vec<usize> = raw
            .iter()
            .map(|n| boundaries[usize::from(*n) % boundaries.len()])
            .collect();
        offsets.sort_unstable();
        offsets
            .as_chunks::<2>()
            .0
            .iter()
            .zip(texts)
            .map(|([start, end], text)| Edit {
                range: *start..*end,
                text,
            })
            .collect()
    }

    fn sorted(edits: &[Edit]) -> Vec<Edit> {
        let mut sorted = edits.to_vec();
        sorted.sort_by_key(|edit| (edit.range.start, edit.range.end));
        sorted
    }

    proptest! {
        #[test]
        fn matches_string_model_and_history_round_trips(
            initial in arb_text(),
            steps in proptest::collection::vec(arb_raw_edits(), 1..12),
        ) {
            let mut buffer = Buffer::new(&initial);
            let mut model = initial.clone();
            let base = Instant::now();
            for (index, raw) in steps.into_iter().enumerate() {
                let edits = sorted(&build_edits(&model, raw));
                let at = base + Duration::from_secs(index as u64);
                let ranges = buffer.edit_at(edits.clone(), at).unwrap();
                for edit in edits.iter().rev() {
                    model.replace_range(edit.range.clone(), &edit.text);
                }
                prop_assert_eq!(text(&buffer), model.clone());
                prop_assert_eq!(ranges.len(), edits.len());
                for (range, edit) in ranges.iter().zip(&edits) {
                    prop_assert_eq!(buffer.slice(range.clone()).to_string(), edit.text.clone());
                }
            }
            let final_text = model;
            while buffer.undo().is_some() {}
            prop_assert_eq!(text(&buffer), initial);
            while buffer.redo().is_some() {}
            prop_assert_eq!(text(&buffer), final_text);
        }
    }
}
