//! Editing commands over a buffer and its selections.

use std::cell::Ref;
use std::ops::Range;
use std::path::Path;

use ropey::Rope;

use crate::buffer::{Buffer, Edit, EditError, Point};
use crate::column::{BoxCorner, ColumnBox};
use crate::io::{self, LoadError, SaveError};
use crate::line_ending::LineEnding;
use crate::movement::{
    self, display_column, line_end, line_start, move_down, move_up, next_grapheme,
    next_word_end_with, prev_grapheme, prev_word_start_with,
};
use crate::pairs::{self, Typing};
use crate::reindent::{IndentStyle, Landing, reindent};
use crate::search::{self, FindError, FindQuery};
use crate::selection::{Motion, Selection, Selections};
use crate::shared::{EditorId, Shared, next_editor_id};
use crate::stamp::{DiskFacts, DiskLook};

mod expand;
mod transform;

pub use expand::SelectionHistory;
pub use transform::Case;

/// Indentation preferences used by tab, outdent and cursor movement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorSettings {
    /// Display width of a tab stop, and the size of one indent level.
    pub tab_width: usize,
    /// Indent with spaces instead of tab characters.
    pub insert_spaces: bool,
    /// Close brackets and quotes as they are typed, wrap selections in them
    /// and delete an empty pair with one backspace.
    pub auto_close: bool,
    /// Move pasted code to the indentation of the cursor, as [`Editor::paste_indented`] does;
    /// the view chooses between that and [`Editor::paste`] by it.
    pub smart_paste: bool,
    /// Which characters pair up and indent the line after them, which the language of the
    /// document decides.
    pub typing: Typing,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            tab_width: 4,
            insert_spaces: true,
            auto_close: true,
            smart_paste: true,
            typing: Typing::default(),
        }
    }
}

/// Text exchanged with the system clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardText {
    /// The copied text, always with `\n` line breaks.
    pub text: String,
    /// Whether the text holds whole lines copied from empty selections.
    pub line_mode: bool,
    /// The indentation, in columns, of the line the first line of the text was copied from, when
    /// it was copied from the middle of that line, so that the text itself has none of it.
    pub first_line_indent: Option<usize>,
}

/// A view of a document: its selections and the commands that edit the text
/// under them.
///
/// Every mutating command is one undoable buffer edit. The text, its undo
/// history and its saved state can be shared with other editors, each with
/// selections of its own; see [`Editor::share`].
#[derive(Debug)]
pub struct Editor {
    shared: Shared,
    id: EditorId,
    selections: Selections,
    settings: EditorSettings,
    // The version of the text the selections are in step with, so edits made
    // through other editors can be followed.
    synced: u64,
    // The box the selections were last made from, so the arrow keys can keep
    // growing it past the end of short lines. Only trusted while the
    // selections still equal what it produces.
    column_box: Option<ColumnBox>,
    // Whether an edit was turned down since this was last asked, because the text is only the
    // start of a file that is still being read.
    refused: bool,
}

impl Clone for Editor {
    /// An independent copy: the text and its history are copied, not
    /// shared. [`Editor::share`] makes an editor over the same text.
    fn clone(&self) -> Self {
        let copy = Self::new(self.shared.buffer().clone());
        copy.shared.document_mut().undo_selections = self
            .shared
            .document()
            .undo_selections
            .iter()
            .map(|(_, selections)| (copy.id, selections.clone()))
            .collect();
        Self {
            selections: self.selections.clone(),
            settings: self.settings.clone(),
            column_box: self.column_box,
            ..copy
        }
    }
}

/// How offsets inside `range` move after an edit that rearranges lines.
struct Shift {
    range: Range<usize>,
    forward: usize,
    back: usize,
}

impl Shift {
    fn apply(shifts: &[Self], offset: usize) -> usize {
        shifts
            .iter()
            .find(|shift| shift.range.contains(&offset) || shift.range.end == offset)
            .map_or(offset, |shift| offset + shift.forward - shift.back)
    }
}

impl Editor {
    /// An editor over `buffer` with one cursor at the start.
    pub fn new(buffer: Buffer) -> Self {
        let synced = buffer.version();
        Self {
            shared: Shared::new(buffer),
            id: next_editor_id(),
            selections: Selections::single(Selection::cursor(0)),
            settings: EditorSettings::default(),
            synced,
            column_box: None,
            refused: false,
        }
    }

    /// A second editor over the same text, with its own selections, which
    /// start where these are. The two see each other's edits at once and
    /// share one undo history and one saved state.
    ///
    /// After an edit through either, the other has to [`Editor::follow`] it
    /// before it is used, so that its selections stay on the text they
    /// were on.
    #[must_use]
    pub fn share(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            id: next_editor_id(),
            selections: self.selections.clone(),
            settings: self.settings.clone(),
            synced: self.synced,
            column_box: None,
            refused: false,
        }
    }

    /// Whether `other` edits the same text.
    #[cfg(test)]
    pub(crate) fn shares_text_with(&self, other: &Self) -> bool {
        self.shared.same(&other.shared)
    }

    /// How many editors, this one included, are over the text.
    #[cfg(test)]
    pub(crate) fn sharers(&self) -> usize {
        self.shared.handles()
    }

    /// Moves the selections through what other editors changed in the text
    /// since these were last in step with it, so they stay on the same
    /// words: a cursor after an edit shifts with it, one inside replaced
    /// text goes to the end of its replacement. When the text was replaced
    /// wholesale, as by a reload, the selections are kept within it.
    ///
    /// Returns whether the text had changed.
    pub fn follow(&mut self) -> bool {
        let (version, changes) = {
            let buffer = self.shared.buffer();
            (buffer.version(), buffer.changes_since(self.synced))
        };
        if version == self.synced {
            return false;
        }
        if let Some(changes) = changes {
            self.selections.follow(&changes);
        } else {
            let len = self.shared.buffer().len();
            self.selections.clamp(len);
        }
        self.column_box = None;
        self.synced = version;
        true
    }

    /// Notes that the selections are in step with the text as it is: for
    /// after commands that edit it and place the selections themselves.
    fn synced(&mut self) {
        self.synced = self.shared.buffer().version();
    }

    /// Loads the file at `path` into a new editor.
    pub fn open(path: &Path) -> Result<Self, LoadError> {
        Buffer::open(path).map(Self::new)
    }

    /// Decodes `bytes` into a new editor; `path` only labels errors. `disk` is
    /// what the file system said of the file before it was read, for telling
    /// later whether another program changed it; see [`Editor::note_disk`].
    pub fn from_bytes(
        bytes: &[u8],
        path: &Path,
        disk: Option<DiskFacts>,
    ) -> Result<Self, LoadError> {
        let mut buffer = Buffer::from(io::decode(bytes, path)?);
        if disk.is_some() {
            buffer.note_disk(path, disk);
        }
        Ok(Self::new(buffer))
    }

    /// Reloads the text from `path`, keeping the cursors where they were as
    /// far as the new text allows. Undo history is cleared.
    ///
    /// Returns whether the text on disk differed from the buffer.
    pub fn reload(&mut self, path: &Path) -> Result<bool, LoadError> {
        let loaded = Buffer::open(path)?;
        Ok(self.replace_buffer(loaded))
    }

    /// Like [`Editor::reload`], for content already read; `path` only labels
    /// errors, and `disk` is as for [`Editor::from_bytes`].
    pub fn reload_from_bytes(
        &mut self,
        bytes: &[u8],
        path: &Path,
        disk: Option<DiskFacts>,
    ) -> Result<bool, LoadError> {
        let mut buffer = Buffer::from(io::decode(bytes, path)?);
        if disk.is_some() {
            buffer.note_disk(path, disk);
        }
        Ok(self.replace_buffer(buffer))
    }

    /// Puts the whole file, `loaded`, in the place of the start of it that the editor was made
    /// from (see [`Buffer::open_start`]), keeping the cursors where they were as far as the new
    /// text allows. The start is the same text, so what was on screen stays where it is.
    ///
    /// Returns whether the text changed; `false` for a file that was all there was.
    pub fn finish_loading(&mut self, loaded: Buffer) -> bool {
        self.replace_buffer(loaded)
    }

    /// Whether an edit was turned down since this was last asked, for the text being only the
    /// start of a file that is still being read; see [`Buffer::open_start`]. Asking clears it.
    pub fn take_refused(&mut self) -> bool {
        std::mem::take(&mut self.refused)
    }

    fn replace_buffer(&mut self, loaded: Buffer) -> bool {
        if !self.shared.buffer_mut().replace_with(loaded) {
            return false;
        }
        self.shared.document_mut().undo_selections.clear();
        let len = self.shared.buffer().len();
        self.selections.clamp(len);
        self.synced();
        true
    }

    /// Writes the buffer to `path` and marks it clean.
    pub fn save(&mut self, path: &Path) -> Result<(), SaveError> {
        self.shared.buffer_mut().save(path)
    }

    /// Whether another program changed the file at `path` since this editor
    /// read or wrote it; see [`Buffer::changed_on_disk`].
    pub fn changed_on_disk(&mut self, path: &Path) -> bool {
        self.shared.buffer_mut().changed_on_disk(path)
    }

    /// See [`Buffer::note_disk`].
    pub fn note_disk(&mut self, path: &Path, facts: Option<DiskFacts>) {
        self.shared.buffer_mut().note_disk(path, facts);
    }

    /// See [`Buffer::follow_rename`].
    pub fn follow_rename(&mut self, path: &Path) {
        self.shared.buffer_mut().follow_rename(path);
    }

    /// See [`Buffer::disk_look`].
    pub fn disk_look(&self, path: &Path, facts: Option<DiskFacts>) -> DiskLook {
        self.shared.buffer().disk_look(path, facts)
    }

    /// See [`Buffer::disk_judge`].
    pub fn disk_judge(&mut self, path: &Path, facts: DiskFacts, bytes: &[u8]) -> bool {
        self.shared.buffer_mut().disk_judge(path, facts, bytes)
    }

    /// The file content as [`Editor::save`] would write it.
    pub fn encode(&self) -> Vec<u8> {
        self.shared.buffer().encode()
    }

    /// [`Editor::encode`] as a job to run later or elsewhere; see
    /// [`Buffer::encoder`].
    pub fn encoder(&self) -> impl FnOnce() -> Vec<u8> + Send + 'static + use<> {
        self.shared.buffer().encoder()
    }

    /// Marks the current text as saved, after the caller wrote
    /// [`Editor::encode`] somewhere itself.
    pub fn mark_saved(&mut self) {
        self.shared.buffer_mut().mark_saved();
    }

    /// Undoes [`Editor::mark_saved`] when that write failed, so the editor
    /// reads dirty again.
    pub fn mark_unsaved(&mut self) {
        self.shared.buffer_mut().mark_unsaved();
    }

    /// Whether the text differs from the last save or load.
    pub fn is_dirty(&self) -> bool {
        self.shared.buffer().is_dirty()
    }

    /// The edited text.
    pub fn buffer(&self) -> Ref<'_, Buffer> {
        self.shared.buffer()
    }

    /// The current selections.
    pub fn selections(&self) -> &Selections {
        &self.selections
    }

    /// The indentation settings.
    pub fn settings(&self) -> &EditorSettings {
        &self.settings
    }

    /// Changes the line ending used when saving; the document then reads
    /// as modified.
    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        if self.shared.buffer().line_ending() != line_ending {
            self.shared.buffer_mut().set_line_ending(line_ending);
            // Only the bytes on disk change, but they do need saving.
            self.shared.buffer_mut().mark_unsaved();
        }
    }

    /// Changes whether saving writes a UTF-8 byte order mark; the document
    /// then reads as modified.
    pub fn set_bom(&mut self, bom: bool) {
        if self.shared.buffer().has_bom() != bom {
            self.shared.buffer_mut().set_bom(bom);
            self.shared.buffer_mut().mark_unsaved();
        }
    }

    /// Mutable indentation settings.
    pub fn settings_mut(&mut self) -> &mut EditorSettings {
        &mut self.settings
    }

    /// Row and 0-based character column of the newest selection's head.
    pub fn cursor_point(&self) -> Point {
        let head = self.selections.newest().head;
        let guard = self.shared.rope();
        let rope = &*guard;
        Point {
            row: rope.byte_to_line(head),
            column: self
                .buffer()
                .slice(line_start(rope, head)..head)
                .chars()
                .count(),
        }
    }

    // Typing

    /// Replaces every selection with `text`.
    pub fn insert(&mut self, text: &str) {
        let edits = self
            .selections
            .iter()
            .map(|s| Edit {
                range: s.range(),
                text: text.to_owned(),
            })
            .collect();
        self.edit_each(edits, false, |range| Selection::cursor(range.end));
    }

    /// Types `text` from the keyboard, closing brackets and quotes on the way.
    ///
    /// Only a single character is treated specially; anything longer, and
    /// every character when [`EditorSettings::auto_close`] is off, is a plain
    /// [`Editor::insert`]. At each cursor:
    ///
    /// - `(`, `[`, `{` insert their pair when the next character is blank, a
    ///   line end, a closing bracket, a quote or one of `,;:`.
    /// - `"`, `'` and `` ` `` do the same, unless the previous character is
    ///   alphanumeric (`don't`), repeats the quote (`"""`) or is `&` or `<`
    ///   before a `'` (Rust lifetimes).
    /// - A closing bracket or quote typed right before the same character
    ///   steps over it.
    /// - With a selection, an opening bracket or quote wraps it and keeps
    ///   the text selected.
    ///
    /// Inserting a pair is part of the typing undo group.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            self.insert(text);
            return;
        };
        let typing = &self.settings.typing;
        let pairing =
            typing.bracket_close(c).is_some() || typing.is_closing_bracket(c) || typing.is_quote(c);
        if !self.settings.auto_close || !pairing {
            self.insert(text);
            return;
        }
        let guard = self.shared.rope();
        let rope = &*guard;
        let steps: Vec<Typed> = self
            .selections
            .iter()
            .map(|s| classify_typed(typing, rope, s, c))
            .collect();
        let close = typing.bracket_close(c).unwrap_or(c);
        let edits = self
            .selections
            .iter()
            .zip(&steps)
            .map(|(s, step)| match step {
                Typed::Insert => Edit {
                    range: s.range(),
                    text: c.to_string(),
                },
                Typed::Pair => Edit {
                    range: s.head..s.head,
                    text: format!("{c}{close}"),
                },
                Typed::StepOver => Edit {
                    range: s.head..s.head,
                    text: String::new(),
                },
                Typed::Wrap => Edit {
                    range: s.range(),
                    text: format!("{c}{}{close}", rope.byte_slice(s.range())),
                },
            })
            .collect();
        let newest = self.selections.newest_index();
        let reversed: Vec<bool> = self.selections.iter().map(Selection::is_reversed).collect();
        drop(guard);
        let Some(ranges) = self.apply(edits, false) else {
            return;
        };
        let items = ranges
            .iter()
            .zip(&steps)
            .zip(reversed)
            .map(|((range, step), reversed)| match step {
                // The cursor lands between a pair and after a typed character.
                Typed::Insert | Typed::Pair | Typed::StepOver => {
                    Selection::cursor(range.start + c.len_utf8())
                }
                Typed::Wrap => {
                    let inner = range.start + c.len_utf8()..range.end - close.len_utf8();
                    if reversed {
                        Selection::new(inner.end, inner.start)
                    } else {
                        Selection::new(inner.start, inner.end)
                    }
                }
            })
            .collect();
        self.set_keeping_newest(items, newest);
    }

    /// Replaces `range` (clamped to the newest selection's line) with `text`.
    ///
    /// Used for input-method composition; the cursor ends after the text.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let head = self.selections.newest().head;
        let (first, last) = (line_start(rope, head), line_end(rope, head));
        let start = self.floor_boundary(range.start.clamp(first, last));
        let end = self.floor_boundary(range.end.clamp(start, last));
        let text = LineEnding::normalize(text).into_owned();
        let inserted = text.len();
        let edit = Edit {
            range: start..end,
            text,
        };
        drop(guard);
        let Some(ranges) = self.apply(vec![edit], false) else {
            return;
        };
        self.selections.transform_ranges(&[(start..end, inserted)]);
        self.replace_newest(Selection::cursor(ranges[0].end));
    }

    /// Inserts `text` at `offset`, wherever the cursors are, as an undo step of its own, and
    /// puts the cursor after it: for what is dropped on a place of the text. Returns false,
    /// changing nothing, when `offset` is not a place in the text.
    pub fn insert_at(&mut self, offset: usize, text: &str) -> bool {
        self.insert_at_mending(offset, text, None)
    }

    /// Like [`Editor::insert_at`], and in the same undo step writes `mend`, a piece of text at
    /// an offset before `offset`, which the text dropped needs there, as the comma that an
    /// entry of a list lacks.
    pub fn insert_at_mending(
        &mut self,
        offset: usize,
        text: &str,
        mend: Option<(usize, &str)>,
    ) -> bool {
        let text = LineEnding::normalize(text).into_owned();
        let mended = mend.map_or(0, |(_, mend)| mend.len());
        let end = offset + mended + text.len();
        let mut edits: Vec<Edit> = mend
            .filter(|(at, _)| *at < offset)
            .map(|(at, mend)| Edit {
                range: at..at,
                text: mend.to_owned(),
            })
            .into_iter()
            .collect();
        edits.push(Edit {
            range: offset..offset,
            text,
        });
        if !self.apply_edits(edits) {
            return false;
        }
        self.set_cursor(end, false);
        true
    }

    /// Splits the line, copying its indentation and trimming trailing blanks.
    ///
    /// The new line gets one more indent level after `{`, `(`, `[` or `:`.
    /// Between a bracket and its closer, the closer moves to its own line at
    /// the original indent and the cursor goes on the indented line between.
    pub fn newline(&mut self) {
        self.newline_with(|_| None);
    }

    /// [`Editor::newline`], with `column` to say how far a new line is indented:
    /// it is given the offset the line breaks at and answers the column the new
    /// line starts at, or `None` to indent it as [`Editor::newline`] does. The
    /// answer is not used where a bracket and its closer enclose the cursor,
    /// which always get the three lines.
    pub fn newline_with(&mut self, column: impl Fn(usize) -> Option<usize>) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let unit = self.indent_unit();
        let style = self.indent_style();
        let mut edits: Vec<Edit> = Vec::with_capacity(self.selections.len());
        // Where each cursor lands inside its inserted text.
        let mut cursors: Vec<usize> = Vec::with_capacity(self.selections.len());
        let mut floor = 0;
        for selection in &self.selections {
            let range = selection.range();
            let line = line_start(rope, range.start);
            let before = rope.byte_slice(line..range.start).to_string();
            let trimmed = before.trim_end_matches([' ', '\t']);
            let start = (line + trimmed.len()).max(floor);
            let mut end = range.end.max(start);
            let indent = &before[..leading_indent_len(&before)];
            let mut text = format!("\n{indent}");
            let opener = trimmed
                .chars()
                .next_back()
                .filter(|c| self.settings.typing.indents_after(*c));
            let rest = rope.byte_slice(end..line_end(rope, end)).to_string();
            let blanks = leading_indent_len(&rest);
            let pair = opener
                .and_then(|opener| self.settings.typing.bracket_close(opener))
                .is_some_and(|close| rest[blanks..].starts_with(close));
            let asked = column(start);
            if opener.is_some() && (pair || asked.is_none()) {
                text.push_str(&unit);
                let cursor = text.len();
                if pair {
                    end += blanks;
                    text.push('\n');
                    text.push_str(indent);
                }
                cursors.push(cursor);
            } else if let Some(column) = asked {
                text = format!("\n{}", style.render(column));
                cursors.push(text.len());
            } else {
                cursors.push(text.len());
            }
            floor = end;
            edits.push(Edit {
                range: start..end,
                text,
            });
        }
        let newest = self.selections.newest_index();
        drop(guard);
        let Some(ranges) = self.apply(edits, true) else {
            return;
        };
        let items = ranges
            .iter()
            .zip(cursors)
            .map(|(range, cursor)| Selection::cursor(range.start + cursor))
            .collect();
        self.set_keeping_newest(items, newest);
    }

    /// Deletes the selection, or the previous grapheme.
    ///
    /// Inside leading spaces (with space indentation) it steps back to the
    /// previous tab stop. Between an empty pair such as `()` or `""` it
    /// deletes both characters, unless [`EditorSettings::auto_close`] is off.
    pub fn backspace(&mut self) {
        let tab_width = self.settings.tab_width.max(1);
        let spaces = self.settings.insert_spaces;
        let auto_close = self.settings.auto_close;
        let typing = self.settings.typing.clone();
        self.delete_by(|rope, s| {
            if !s.is_empty() || s.head == 0 {
                return s.range();
            }
            if auto_close && let Some(pair) = pairs::empty_pair_around(&typing, rope, s.head) {
                return pair;
            }
            let column = s.head - line_start(rope, s.head);
            let in_indent = rope
                .byte_slice(s.head - column..s.head)
                .bytes()
                .all(|b| b == b' ');
            let start = if spaces && column > 0 && in_indent {
                s.head - (column - (column - 1) / tab_width * tab_width)
            } else {
                prev_grapheme(rope, s.head)
            };
            start..s.head
        });
    }

    /// Deletes the selection, or the next grapheme.
    pub fn delete(&mut self) {
        self.delete_by(|rope, s| {
            if s.is_empty() {
                s.head..next_grapheme(rope, s.head)
            } else {
                s.range()
            }
        });
    }

    /// Deletes the selection, or back to the previous word start.
    pub fn delete_word_left(&mut self) {
        let words = self.settings.typing.word_chars.clone();
        self.delete_by(|rope, s| {
            if s.is_empty() {
                prev_word_start_with(rope, s.head, &words)..s.head
            } else {
                s.range()
            }
        });
    }

    /// Deletes the selection, or forward to the next word end.
    pub fn delete_word_right(&mut self) {
        let words = self.settings.typing.word_chars.clone();
        self.delete_by(|rope, s| {
            if s.is_empty() {
                s.head..next_word_end_with(rope, s.head, &words)
            } else {
                s.range()
            }
        });
    }

    /// Inserts indentation up to the next tab stop, or indents the touched lines
    /// when a selection spans several lines.
    pub fn tab(&mut self) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let multiline = self.selections.iter().any(|s| {
            let range = s.range();
            rope.byte_to_line(range.start) != rope.byte_to_line(range.end)
        });
        if multiline {
            drop(guard);
            self.indent_lines();
            return;
        }
        let tab_width = self.settings.tab_width.max(1);
        let spaces = self.settings.insert_spaces;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                let range = s.range();
                let text = if spaces {
                    let column = display_column(rope, range.start, tab_width);
                    " ".repeat(tab_width - column % tab_width)
                } else {
                    "\t".to_owned()
                };
                Edit { range, text }
            })
            .collect();
        drop(guard);
        self.edit_each(edits, false, |range| Selection::cursor(range.end));
    }

    /// Removes one indent level from every touched line.
    pub fn outdent(&mut self) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let tab_width = self.settings.tab_width.max(1);
        let edits = self
            .touched_rows()
            .into_iter()
            .filter_map(|row| {
                let start = rope.line_to_byte(row);
                let line = rope.byte_slice(start..line_end(rope, start)).to_string();
                let len = if line.starts_with('\t') {
                    1
                } else {
                    line.bytes()
                        .take(tab_width)
                        .take_while(|&b| b == b' ')
                        .count()
                };
                (len > 0).then(|| Edit {
                    range: start..start + len,
                    text: String::new(),
                })
            })
            .collect();
        drop(guard);
        self.edit_transform(edits, true);
    }

    // Cursors and selections

    /// Applies `motion` to every cursor, extending the selections when `extend`.
    pub fn move_cursors(&mut self, motion: Motion, extend: bool) {
        self.shared.buffer_mut().break_undo_group();
        self.selections.move_cursors_with(
            &self.shared.rope(),
            motion,
            extend,
            self.settings.tab_width,
            &self.settings.typing.word_chars,
        );
    }

    /// Moves every cursor with `step`, given the text, a head and its goal
    /// column; see [`Selections::move_heads`].
    pub fn move_cursors_with(
        &mut self,
        extend: bool,
        mut step: impl FnMut(&Rope, usize, Option<usize>) -> (usize, usize),
    ) {
        self.shared.buffer_mut().break_undo_group();
        let guard = self.shared.rope();
        let rope = &*guard;
        self.selections
            .move_heads(extend, |head, goal| step(rope, head, goal));
    }

    /// Collapses to a single cursor at `offset`; with `extend` the newest anchor stays.
    pub fn set_cursor(&mut self, offset: usize, extend: bool) {
        self.shared.buffer_mut().break_undo_group();
        let offset = self.floor_boundary(offset);
        let anchor = if extend {
            self.selections.newest().anchor
        } else {
            offset
        };
        self.selections = Selections::single(Selection::new(anchor, offset));
    }

    /// Replaces the selections with `ranges`, as `(anchor, head)` offsets
    /// moved back to character boundaries within the text, and makes the one
    /// at `newest` the newest. Nothing changes when `ranges` is empty.
    pub fn restore_selections(&mut self, ranges: &[(usize, usize)], newest: usize) {
        let newest = newest.min(ranges.len().saturating_sub(1));
        let selection = |&(anchor, head): &(usize, usize)| {
            Selection::new(self.floor_boundary(anchor), self.floor_boundary(head))
        };
        // The set takes the last selection as the newest.
        let mut items: Vec<Selection> = ranges
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != newest)
            .map(|(_, range)| selection(range))
            .collect();
        items.extend(ranges.get(newest).map(selection));
        self.shared.buffer_mut().break_undo_group();
        self.selections.set(items);
    }

    /// Adds a cursor at `offset` and makes it the newest.
    pub fn add_cursor(&mut self, offset: usize) {
        self.shared.buffer_mut().break_undo_group();
        let offset = self.floor_boundary(offset);
        self.selections.add(Selection::cursor(offset));
    }

    /// Selects the word around `offset`.
    pub fn select_word_at(&mut self, offset: usize) {
        self.shared.buffer_mut().break_undo_group();
        let offset = self.floor_boundary(offset);
        self.selections.select_word_at_with(
            &self.shared.rope(),
            offset,
            &self.settings.typing.word_chars,
        );
    }

    /// Selects line `row` including its line break.
    pub fn select_line(&mut self, row: usize) {
        self.shared.buffer_mut().break_undo_group();
        let row = row.min(self.shared.buffer().line_count() - 1);
        let start = self.shared.rope().line_to_byte(row);
        self.selections = Selections::single(Selection::new(start, self.line_after(row)));
    }

    /// Selects the whole text.
    pub fn select_all(&mut self) {
        self.shared.buffer_mut().break_undo_group();
        self.selections.select_all(&self.shared.rope());
    }

    /// Adds a cursor on the line above every selection head.
    pub fn add_cursor_above(&mut self) {
        self.add_cursors_vertically(true);
    }

    /// Adds a cursor on the line below every selection head.
    pub fn add_cursor_below(&mut self) {
        self.add_cursors_vertically(false);
    }

    /// Replaces the selections with the box of cells between two corners: one
    /// selection per line, see [`ColumnBox::selections`]. The line of `head`
    /// holds the newest. Typing, deleting and pasting then act on every line.
    pub fn select_box(&mut self, anchor: BoxCorner, head: BoxCorner) {
        self.shared.buffer_mut().break_undo_group();
        let column_box = ColumnBox { anchor, head };
        let selections = column_box.selections(&self.shared.rope(), self.settings.tab_width);
        self.selections.set(selections);
        self.column_box = Some(column_box);
    }

    /// Moves the box's moving corner by `rows` and `columns`, starting a box at
    /// the newest selection when the selections are not one.
    ///
    /// Columns count display cells and may pass the end of a line, so a box
    /// can be grown over a ragged edge and come back.
    pub fn extend_box(&mut self, rows: isize, columns: isize) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let current = self
            .column_box
            .filter(|column_box| self.is_box(column_box))
            .unwrap_or_else(|| {
                let newest = self.selections.newest();
                let tab_width = self.settings.tab_width;
                ColumnBox {
                    anchor: BoxCorner::at(rope, newest.anchor, tab_width),
                    head: BoxCorner::at(rope, newest.head, tab_width),
                }
            });
        let moved = current.moved(rope, rows, columns);
        drop(guard);
        self.select_box(moved.anchor, moved.head);
    }

    /// Whether the selections are exactly what `column_box` selects.
    fn is_box(&self, column_box: &ColumnBox) -> bool {
        let mut probe = self.selections.clone();
        probe.set(column_box.selections(&self.shared.rope(), self.settings.tab_width));
        probe == self.selections
    }

    /// Selects the word at an empty newest cursor, otherwise adds the next
    /// occurrence of the newest selection's text, wrapping around the end.
    pub fn select_next_occurrence(&mut self) {
        self.shared.buffer_mut().break_undo_group();
        let guard = self.shared.rope();
        let rope = &*guard;
        let newest = *self.selections.newest();
        if newest.is_empty() {
            let word =
                movement::word_range_with(rope, newest.head, &self.settings.typing.word_chars);
            if !word.is_empty() {
                drop(guard);
                self.replace_newest(Selection::new(word.start, word.end));
            }
            return;
        }
        let range = newest.range();
        let needle = rope.byte_slice(range.clone()).to_string();
        let text = rope.to_string();
        let (after, before): (Vec<usize>, Vec<usize>) = text
            .match_indices(&needle)
            .map(|(index, _)| index)
            .partition(|&index| index >= range.end);
        // Touching selections would merge, so candidates must keep a gap.
        let found = after.into_iter().chain(before).find(|&start| {
            self.selections.iter().all(|s| {
                let taken = s.range();
                start > taken.end || start + needle.len() < taken.start
            })
        });
        if let Some(start) = found {
            self.selections
                .add(Selection::new(start, start + needle.len()));
        }
    }

    // Lines

    /// Copies the touched lines below themselves.
    pub fn duplicate_lines(&mut self) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let mut edits = Vec::new();
        let mut shifts = Vec::new();
        let mut grown = 0;
        for (first, last) in self.line_blocks() {
            let start = rope.line_to_byte(first);
            let end = line_end(rope, rope.line_to_byte(last));
            let content = rope.byte_slice(start..end).to_string();
            let next = self.line_after(last);
            let (at, text) = if next > end {
                (next, content + "\n")
            } else {
                (end, format!("\n{content}"))
            };
            grown += text.len();
            shifts.push(Shift {
                range: start..next,
                forward: grown,
                back: 0,
            });
            edits.push(Edit {
                range: at..at,
                text,
            });
        }
        drop(guard);
        self.edit_shifting(edits, &shifts);
    }

    /// Deletes the touched lines.
    pub fn delete_lines(&mut self) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let edits: Vec<Edit> = self
            .line_blocks()
            .into_iter()
            .map(|(first, last)| {
                let start = rope.line_to_byte(first);
                let next = self.line_after(last);
                // The last line has no break of its own, so the previous one goes.
                let start = if next == rope.len_bytes() {
                    start.saturating_sub(1)
                } else {
                    start
                };
                Edit {
                    range: start..next,
                    text: String::new(),
                }
            })
            .collect();
        drop(guard);
        let Some(ranges) = self.apply(edits, true) else {
            return;
        };
        let guard = self.shared.rope();
        let rope = &*guard;
        let items = ranges
            .iter()
            .map(|r| Selection::cursor(line_start(rope, r.start)))
            .collect();
        self.selections.set(items);
    }

    /// Swaps the touched lines with the line above; a no-op at the top.
    pub fn move_lines_up(&mut self) {
        self.move_lines(true);
    }

    /// Swaps the touched lines with the line below; a no-op at the bottom.
    pub fn move_lines_down(&mut self) {
        self.move_lines(false);
    }

    /// Comments the touched lines with `prefix` at their shared indent, or
    /// removes it when every non-blank line already carries it.
    pub fn toggle_line_comment(&mut self, prefix: &str) {
        let marker = prefix.trim_end();
        if marker.is_empty() {
            return;
        }
        let prefix = LineEnding::normalize(prefix);
        let guard = self.shared.rope();
        let rope = &*guard;
        let lines: Vec<(usize, String)> = self
            .touched_rows()
            .into_iter()
            .map(|row| {
                let start = rope.line_to_byte(row);
                let text = rope.byte_slice(start..line_end(rope, start)).to_string();
                (start, text)
            })
            .filter(|(_, line)| !line.trim().is_empty())
            .collect();
        let Some(indent) = lines.iter().map(|(_, l)| leading_indent_len(l)).min() else {
            return;
        };
        let commented = lines
            .iter()
            .all(|(_, line)| line[leading_indent_len(line)..].starts_with(marker));
        let edits = lines
            .iter()
            .map(|(start, line)| {
                if commented {
                    let at = start + leading_indent_len(line);
                    let len = if line[at - start..].starts_with(&*prefix) {
                        prefix.len()
                    } else {
                        marker.len()
                    };
                    Edit {
                        range: at..at + len,
                        text: String::new(),
                    }
                } else {
                    Edit {
                        range: start + indent..start + indent,
                        text: prefix.to_string(),
                    }
                }
            })
            .collect();
        drop(guard);
        self.edit_transform(edits, true);
    }

    // Clipboard

    /// The selected text, or the touched lines when every selection is empty.
    pub fn copy(&self) -> ClipboardText {
        let guard = self.shared.rope();
        let rope = &*guard;
        if self.selections.iter().all(Selection::is_empty) {
            let mut text = String::new();
            for row in self.touched_rows() {
                let start = rope.line_to_byte(row);
                text.push_str(&rope.byte_slice(start..line_end(rope, start)).to_string());
                text.push('\n');
            }
            return ClipboardText {
                text,
                line_mode: true,
                first_line_indent: None,
            };
        }
        let parts: Vec<String> = self
            .selections
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| rope.byte_slice(s.range()).to_string())
            .collect();
        ClipboardText {
            text: parts.join("\n"),
            line_mode: false,
            first_line_indent: self.mid_line_indent(),
        }
    }

    /// The indentation of the line the first selection that holds text starts on, when it starts
    /// after something other than that indentation.
    fn mid_line_indent(&self) -> Option<usize> {
        let guard = self.shared.rope();
        let rope = &*guard;
        let start = self
            .selections
            .iter()
            .find(|s| !s.is_empty())?
            .range()
            .start;
        let before = rope.byte_slice(line_start(rope, start)..start).to_string();
        before
            .contains(|ch| ch != ' ' && ch != '\t')
            .then(|| self.indent_style().width_of(&before))
    }

    fn indent_style(&self) -> IndentStyle {
        IndentStyle {
            tab_width: self.settings.tab_width,
            insert_spaces: self.settings.insert_spaces,
        }
    }

    /// Copies, then removes the selected text or the touched lines.
    pub fn cut(&mut self) -> ClipboardText {
        let clip = self.copy();
        if clip.line_mode {
            self.delete_lines();
        } else {
            let edits = self
                .selections
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| Edit {
                    range: s.range(),
                    text: String::new(),
                })
                .collect();
            self.edit_transform(edits, true);
        }
        clip
    }

    /// Inserts `clip`.
    ///
    /// Line-mode text goes above each cursor's line. When the clipboard holds
    /// as many lines as there are cursors, each cursor gets one line.
    pub fn paste(&mut self, clip: &ClipboardText) {
        if clip.text.is_empty() {
            return;
        }
        let text = LineEnding::normalize(&clip.text);
        let (shares, _) = self.shares(&text, clip.line_mode);
        self.insert_shares(&shares, clip.line_mode);
    }

    /// Inserts `clip` like [`Editor::paste`], with text of several lines first moved to the
    /// indentation of each cursor, in the style of the file.
    ///
    /// Whole lines are moved before they go in. Other text goes in as it is and is moved in a
    /// second undo step, so undoing once leaves the paste as it was copied. Lines handed out one
    /// to each cursor are not touched.
    pub fn paste_indented(&mut self, clip: &ClipboardText) {
        if clip.text.is_empty() {
            return;
        }
        let text = LineEnding::normalize(&clip.text);
        let (shares, distributed) = self.shares(&text, clip.line_mode);
        if distributed || !text.contains('\n') {
            self.insert_shares(&shares, clip.line_mode);
            return;
        }
        let whole_lines = clip.line_mode && self.selections.iter().all(Selection::is_empty);
        let style = self.indent_style();
        let moved: Vec<String> = self
            .selections
            .iter()
            .map(|s| reindent(&text, self.landing(s, whole_lines, clip), style))
            .collect();
        if whole_lines {
            self.insert_shares(&moved, true);
            return;
        }
        let Some(ranges) = self.insert_shares(&shares, false) else {
            return;
        };
        if moved.iter().all(|moved| *moved == *text) {
            return;
        }
        let edits = ranges
            .into_iter()
            .zip(moved)
            .map(|(range, text)| Edit { range, text })
            .collect();
        self.edit_each(edits, true, |range| Selection::cursor(range.end));
    }

    /// Where the text of `clip` goes for `selection`.
    fn landing(&self, selection: &Selection, whole_lines: bool, clip: &ClipboardText) -> Landing {
        let guard = self.shared.rope();
        let rope = &*guard;
        let style = self.indent_style();
        let at = if whole_lines {
            selection.head
        } else {
            selection.range().start
        };
        let start = line_start(rope, at);
        let line = rope.byte_slice(start..line_end(rope, at));
        let indent: String = line
            .chars()
            .take_while(|ch| *ch == ' ' || *ch == '\t')
            .collect();
        // A cursor inside the indentation only has the part before it to go by.
        let column = at - start;
        let target = if whole_lines || column > indent.len() {
            style.width_of(&indent)
        } else {
            style.width_of(&indent[..column])
        };
        Landing {
            target,
            at_line_start: whole_lines,
            first_line_indent: clip.first_line_indent.filter(|_| !whole_lines),
        }
    }

    /// What each selection receives of `text`: its own line when there are as many lines as
    /// selections, which is also returned, else all of it.
    fn shares<'a>(&self, text: &'a str, line_mode: bool) -> (Vec<&'a str>, bool) {
        let parts: Vec<&str> = if line_mode {
            text.split_inclusive('\n').collect()
        } else {
            text.split('\n').collect()
        };
        let distribute = self.selections.len() > 1 && parts.len() == self.selections.len();
        let shares = (0..self.selections.len())
            .map(|index| if distribute { parts[index] } else { text })
            .collect();
        (shares, distribute)
    }

    /// Puts `shares`, one for each selection, in place of the selections, or above their lines
    /// for whole lines. Returns the ranges the texts now cover, unless they are whole lines.
    fn insert_shares(
        &mut self,
        shares: &[impl AsRef<str>],
        line_mode: bool,
    ) -> Option<Vec<Range<usize>>> {
        if line_mode && self.selections.iter().all(Selection::is_empty) {
            let guard = self.shared.rope();
            let rope = &*guard;
            let mut edits: Vec<Edit> = Vec::new();
            for (index, s) in self.selections.iter().enumerate() {
                let at = line_start(rope, s.head);
                let mut piece = shares[index].as_ref().to_owned();
                if !piece.ends_with('\n') {
                    piece.push('\n');
                }
                // One edit per row keeps cursor transformation unambiguous.
                match edits.last_mut() {
                    Some(last) if last.range.start == at => last.text.push_str(&piece),
                    _ => edits.push(Edit {
                        range: at..at,
                        text: piece,
                    }),
                }
            }
            drop(guard);
            self.edit_transform(edits, true);
            return None;
        }
        let edits = self
            .selections
            .iter()
            .zip(shares)
            .map(|(s, share)| Edit {
                range: s.range(),
                text: share.as_ref().to_owned(),
            })
            .collect();
        self.edit_each(edits, true, |range| Selection::cursor(range.end))
    }

    // Find and replace

    /// Byte ranges of the non-overlapping, non-empty matches of `query` in
    /// the text, in order, at most 100 000 of them.
    pub fn find_all(&self, query: &FindQuery) -> Result<Vec<Range<usize>>, FindError> {
        search::find_all(&self.shared.rope(), query)
    }

    /// Collapses to a single selection over `range`, normally a match.
    pub fn select_match(&mut self, range: Range<usize>) {
        self.shared.buffer_mut().break_undo_group();
        let start = self.floor_boundary(range.start);
        let end = self.floor_boundary(range.end).max(start);
        self.selections = Selections::single(Selection::new(start, end));
    }

    /// The first match starting at or after `from`, or ending at or before
    /// it when `backwards`, wrapping around the text.
    ///
    /// Step through matches by passing the end (or, backwards, the start) of
    /// the current one. An invalid query finds nothing; use
    /// [`Editor::find_all`] to learn why.
    pub fn find_next(
        &self,
        query: &FindQuery,
        from: usize,
        backwards: bool,
    ) -> Option<Range<usize>> {
        let matches = self.find_all(query).ok()?;
        let index = if backwards {
            let before = matches.partition_point(|m| m.end <= from);
            before.checked_sub(1).or(matches.len().checked_sub(1))?
        } else {
            let before = matches.partition_point(|m| m.start < from);
            if before < matches.len() { before } else { 0 }
        };
        matches.get(index).cloned()
    }

    /// Replaces the match of `query` at `range` with `replacement`, as one
    /// undo step. Returns `false`, changing nothing, when `query` does not
    /// match exactly there any more.
    ///
    /// For a regular expression the replacement expands `$1` and `${name}`
    /// (`$$` is a dollar sign) and reads `\n`, `\t` and `\\`. Selections stay
    /// on their text; one that covered the match now covers the replacement.
    pub fn replace(&mut self, query: &FindQuery, range: Range<usize>, replacement: &str) -> bool {
        let Ok(Some(edit)) = search::replace_edit(&self.shared.rope(), query, &range, replacement)
        else {
            return false;
        };
        self.edit_transform(vec![edit], true);
        true
    }

    /// Replaces every match of `query` as one undo step and returns how many
    /// there were. The replacement is read as in [`Editor::replace`].
    ///
    /// Unlike [`Editor::find_all`] the number of matches is not capped.
    pub fn replace_all(&mut self, query: &FindQuery, replacement: &str) -> usize {
        let Ok(edits) = search::replace_all_edits(&self.shared.rope(), query, replacement) else {
            return 0;
        };
        let count = edits.len();
        self.edit_transform(edits, true);
        count
    }

    /// Applies edits from elsewhere, such as a language server's rename or
    /// formatting, as one undo step; cursors keep their places in the text
    /// around them. Ranges refer to the current text and must not overlap.
    /// Returns false, changing nothing, when they are invalid.
    pub fn apply_edits(&mut self, edits: Vec<Edit>) -> bool {
        self.apply_checked(edits, true, false)
    }

    /// Like [`Editor::apply_edits`], but the edits join the last undo step instead of making one
    /// of their own, so that one undo reverts them together with what came before, as when
    /// formatting what was just pasted.
    pub fn apply_edits_joined(&mut self, edits: Vec<Edit>) -> bool {
        self.apply_checked(edits, false, true)
    }

    /// Like [`Editor::apply_edits`], for edits that belong to what was just
    /// typed, such as the copies of a snippet's placeholder that follow it:
    /// they join the undo step of the typing under way instead of being a
    /// step of their own.
    pub fn apply_edits_with_typing(&mut self, edits: Vec<Edit>) -> bool {
        self.apply_checked(edits, false, false)
    }

    /// Checks `edits` and applies them: as an undo step of their own when
    /// `isolated`, as part of the last one when `joined`, else with the
    /// typing under way.
    fn apply_checked(&mut self, edits: Vec<Edit>, isolated: bool, joined: bool) -> bool {
        if edits.is_empty() {
            return true;
        }
        let len = self.shared.buffer().len();
        let guard = self.shared.rope();
        let rope = &*guard;
        let on_boundary = |offset: usize| offset == len || rope.byte(offset) & 0xC0 != 0x80;
        let mut sorted = edits;
        sorted.sort_by_key(|edit| (edit.range.start, edit.range.end));
        let valid = sorted.iter().all(|edit| {
            edit.range.start <= edit.range.end
                && edit.range.end <= len
                && on_boundary(edit.range.start)
                && on_boundary(edit.range.end)
        }) && sorted
            .windows(2)
            .all(|pair| pair[0].range.end <= pair[1].range.start);
        if !valid {
            return false;
        }
        drop(guard);
        let changes: Vec<(Range<usize>, usize)> = sorted
            .iter()
            .map(|edit| (edit.range.clone(), edit.text.len()))
            .collect();
        if self.apply_grouped(sorted, isolated, joined).is_some() {
            self.selections.transform_ranges(&changes);
        }
        true
    }

    /// Tidies the text before a save: removes spaces and tabs at line ends
    /// and ends the text with a line break, as requested. One undo step;
    /// cursors keep their places. Returns whether anything changed.
    pub fn prepare_for_save(
        &mut self,
        trim_trailing_whitespace: bool,
        final_newline: bool,
    ) -> bool {
        let guard = self.shared.rope();
        let rope = &*guard;
        let mut edits = Vec::new();
        if trim_trailing_whitespace {
            for row in 0..rope.len_lines() {
                let start = rope.line_to_byte(row);
                let line = rope.line(row);
                let text = line.to_string();
                let content = text.trim_end_matches(['\n', '\r']);
                let kept = content.trim_end_matches([' ', '\t']).len();
                if kept < content.len() {
                    edits.push(Edit {
                        range: start + kept..start + content.len(),
                        text: String::new(),
                    });
                }
            }
        }
        let len = rope.len_bytes();
        if final_newline && len > 0 && rope.byte(len - 1) != b'\n' {
            edits.push(Edit {
                range: len..len,
                text: "\n".to_owned(),
            });
        }
        if edits.is_empty() {
            return false;
        }
        drop(guard);
        self.edit_transform(edits, true);
        true
    }

    // Brackets

    /// The bracket next to `offset` and its partner, as byte offsets in that
    /// order, for `()`, `[]` and `{}`.
    ///
    /// A bracket just before `offset` is preferred over one just after it.
    /// Strings and comments are not understood, and each direction is
    /// searched for at most 100 000 characters.
    pub fn matching_bracket(&self, offset: usize) -> Option<(usize, usize)> {
        pairs::matching_bracket(&self.settings.typing, &self.shared.rope(), offset)
    }

    /// Moves every cursor that is next to a bracket across to its partner,
    /// staying on the same side: a cursor after `(` lands after the `)`, one
    /// before `)` lands before the `(`. Selections collapse to the new
    /// cursor; the others stay.
    pub fn jump_to_bracket(&mut self) {
        self.shared.buffer_mut().break_undo_group();
        let guard = self.shared.rope();
        let rope = &*guard;
        let typing = &self.settings.typing;
        self.selections.map(|s| {
            match pairs::matching_bracket(typing, rope, s.head) {
                // Brackets are one byte, so `+ 1` steps over the partner.
                Some((bracket, partner)) if bracket < s.head => Selection::cursor(partner + 1),
                Some((_, partner)) => Selection::cursor(partner),
                None => *s,
            }
        });
    }

    // History

    /// Reverts the last change group and restores the selections it started from.
    pub fn undo(&mut self) {
        let step = self.shared.buffer().undo_depth();
        let Some(ranges) = self.shared.buffer_mut().undo() else {
            return;
        };
        // Cursors go back to where they were only for the editor that made
        // the step; another one is put around the restored text.
        let before = step.checked_sub(1).and_then(|index| {
            let document = self.shared.document();
            let (owner, before) = document.undo_selections.get(index)?;
            (*owner == self.id).then(|| before.clone())
        });
        if let Some(before) = before {
            self.selections = before;
            let len = self.shared.buffer().len();
            self.selections.clamp(len);
        } else {
            let items = ranges.iter().map(|r| Selection::new(r.start, r.end));
            self.selections.set(items.collect());
        }
        self.synced();
    }

    /// Reapplies the last undone change group with cursors after the new text.
    pub fn redo(&mut self) {
        let redone = self.shared.buffer_mut().redo();
        if let Some(ranges) = redone {
            let items = ranges.iter().map(|r| Selection::cursor(r.end));
            self.selections.set(items.collect());
            self.synced();
        }
    }

    // Helpers

    fn floor_boundary(&self, offset: usize) -> usize {
        let guard = self.shared.rope();
        let rope = &*guard;
        rope.char_to_byte(rope.byte_to_char(offset.min(rope.len_bytes())))
    }

    /// Start of the line after `row`, or the text end for the last line.
    fn line_after(&self, row: usize) -> usize {
        let guard = self.shared.rope();
        let rope = &*guard;
        if row + 1 < rope.len_lines() {
            rope.line_to_byte(row + 1)
        } else {
            rope.len_bytes()
        }
    }

    fn apply(&mut self, edits: Vec<Edit>, isolated: bool) -> Option<Vec<Range<usize>>> {
        self.apply_grouped(edits, isolated, false)
    }

    /// Applies `edits`, as part of the last undo step when `joined`.
    fn apply_grouped(
        &mut self,
        edits: Vec<Edit>,
        isolated: bool,
        joined: bool,
    ) -> Option<Vec<Range<usize>>> {
        // Typing goes on with the step of the typing before it, unless another editor made that.
        if isolated || (!joined && self.last_step_is_of_another()) {
            self.shared.buffer_mut().break_undo_group();
        }
        let depth = self.shared.buffer().undo_depth();
        let before = self.selections.clone();
        // Commands only build valid edits; a rejected one leaves the text untouched.
        let result = if joined {
            self.shared.buffer_mut().edit_joined(edits)
        } else {
            self.shared.buffer_mut().edit(edits)
        };
        if result == Err(EditError::StillLoading) {
            self.refused = true;
        }
        let ranges = result.ok()?;
        if self.shared.buffer().undo_depth() > depth {
            let mut document = self.shared.document_mut();
            document.undo_selections.truncate(depth);
            document.undo_selections.push((self.id, before));
        }
        if isolated {
            self.shared.buffer_mut().break_undo_group();
        }
        self.synced();
        Some(ranges)
    }

    /// Whether the last undo step was made by another editor over the text, so that undoing it
    /// puts back that editor's selections, not these.
    fn last_step_is_of_another(&self) -> bool {
        let depth = self.shared.buffer().undo_depth();
        let document = self.shared.document();
        depth
            .checked_sub(1)
            .and_then(|index| document.undo_selections.get(index))
            .is_some_and(|(owner, _)| *owner != self.id)
    }

    /// Applies one edit per selection and places each selection from the
    /// range its edit now covers.
    fn edit_each(
        &mut self,
        edits: Vec<Edit>,
        isolated: bool,
        place: impl Fn(&Range<usize>) -> Selection,
    ) -> Option<Vec<Range<usize>>> {
        let newest = self.selections.newest_index();
        let ranges = self.apply(edits, isolated)?;
        let items = ranges.iter().map(place).collect();
        self.set_keeping_newest(items, newest);
        Some(ranges)
    }

    /// Applies edits and moves the selections through them.
    fn edit_transform(&mut self, edits: Vec<Edit>, isolated: bool) {
        if edits.is_empty() {
            return;
        }
        let changes: Vec<(Range<usize>, usize)> = edits
            .iter()
            .map(|e| (e.range.clone(), e.text.len()))
            .collect();
        if self.apply(edits, isolated).is_some() {
            self.selections.transform_ranges(&changes);
        }
    }

    fn edit_shifting(&mut self, edits: Vec<Edit>, shifts: &[Shift]) {
        if edits.is_empty() || self.apply(edits, true).is_none() {
            return;
        }
        // Moving a line below the last one leaves no next line for a selection end to point at.
        let len = self.shared.buffer().len();
        self.selections.map(|s| Selection {
            anchor: Shift::apply(shifts, s.anchor).min(len),
            head: Shift::apply(shifts, s.head).min(len),
            goal: s.goal,
        });
    }

    fn delete_by(&mut self, range_of: impl Fn(&Rope, &Selection) -> Range<usize>) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let mut floor = 0;
        let edits = self
            .selections
            .iter()
            .map(|s| {
                let range = range_of(rope, s);
                let start = range.start.max(floor);
                let end = range.end.max(start);
                floor = end;
                Edit {
                    range: start..end,
                    text: String::new(),
                }
            })
            .collect();
        drop(guard);
        self.edit_each(edits, false, |range| Selection::cursor(range.start));
    }

    /// Replaces the selections; `items[newest]` stays the newest one.
    fn set_keeping_newest(&mut self, mut items: Vec<Selection>, newest: usize) {
        let Some(last) = items.len().checked_sub(1) else {
            return;
        };
        items.swap(newest.min(last), last);
        self.selections.set(items);
    }

    fn replace_newest(&mut self, selection: Selection) {
        let newest = self.selections.newest_index();
        let mut items: Vec<Selection> = self.selections.iter().copied().collect();
        items[newest] = selection;
        self.set_keeping_newest(items, newest);
    }

    /// Rows covered by the selections; a selection ending at a line start
    /// does not touch that last line.
    fn touched_rows(&self) -> Vec<usize> {
        let guard = self.shared.rope();
        let rope = &*guard;
        let mut rows = Vec::new();
        for s in &self.selections {
            let range = s.range();
            let first = rope.byte_to_line(range.start);
            let mut last = rope.byte_to_line(range.end);
            if last > first && range.end == rope.line_to_byte(last) {
                last -= 1;
            }
            rows.extend(first..=last);
        }
        rows.dedup();
        rows
    }

    /// Inclusive row ranges of consecutive touched rows.
    fn line_blocks(&self) -> Vec<(usize, usize)> {
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        for row in self.touched_rows() {
            match blocks.last_mut() {
                Some((_, last)) if *last + 1 == row => *last = row,
                _ => blocks.push((row, row)),
            }
        }
        blocks
    }

    /// One indent level as typed text.
    fn indent_unit(&self) -> String {
        if self.settings.insert_spaces {
            " ".repeat(self.settings.tab_width.max(1))
        } else {
            "\t".to_owned()
        }
    }

    fn indent_lines(&mut self) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let unit = self.indent_unit();
        let edits = self
            .touched_rows()
            .into_iter()
            .filter(|&row| self.shared.buffer().line_len(row) > 0)
            .map(|row| {
                let start = rope.line_to_byte(row);
                Edit {
                    range: start..start,
                    text: unit.clone(),
                }
            })
            .collect();
        drop(guard);
        self.edit_transform(edits, true);
    }

    fn move_lines(&mut self, up: bool) {
        let guard = self.shared.rope();
        let rope = &*guard;
        let mut edits = Vec::new();
        let mut shifts = Vec::new();
        for (first, last) in self.line_blocks() {
            let neighbor = if up {
                first.checked_sub(1)
            } else {
                Some(last + 1).filter(|&row| row < rope.len_lines())
            };
            let Some(neighbor) = neighbor else {
                continue;
            };
            let start = rope.line_to_byte(first);
            let end = line_end(rope, rope.line_to_byte(last));
            let other_start = rope.line_to_byte(neighbor);
            let other_end = line_end(rope, other_start);
            let block = rope.byte_slice(start..end).to_string();
            let other = rope.byte_slice(other_start..other_end).to_string();
            let step = other.len() + 1;
            let (range, text, forward, back) = if up {
                (other_start..end, format!("{block}\n{other}"), 0, step)
            } else {
                (start..other_end, format!("{other}\n{block}"), step, 0)
            };
            edits.push(Edit { range, text });
            shifts.push(Shift {
                range: start..self.line_after(last),
                forward,
                back,
            });
        }
        drop(guard);
        self.edit_shifting(edits, &shifts);
    }

    fn add_cursors_vertically(&mut self, up: bool) {
        self.shared.buffer_mut().break_undo_group();
        let guard = self.shared.rope();
        let rope = &*guard;
        let tab_width = self.settings.tab_width;
        let last_row = rope.len_lines() - 1;
        let added: Vec<Selection> = self
            .selections
            .iter()
            .filter(|s| {
                let row = rope.byte_to_line(s.head);
                if up { row > 0 } else { row < last_row }
            })
            .map(|s| {
                let (offset, goal) = if up {
                    move_up(rope, s.head, s.goal, tab_width)
                } else {
                    move_down(rope, s.head, s.goal, tab_width)
                };
                Selection {
                    goal: Some(goal),
                    ..Selection::cursor(offset)
                }
            })
            .collect();
        for selection in added {
            self.selections.add(selection);
        }
    }
}

/// Byte length of the leading spaces and tabs of `line`.
fn leading_indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// What typing one bracket or quote does at one selection.
enum Typed {
    /// The character replaces the selection.
    Insert,
    /// The character and its closer go in, with the cursor between.
    Pair,
    /// The character is already there; the cursor moves over it.
    StepOver,
    /// The selection is wrapped, and stays selected.
    Wrap,
}

fn classify_typed(typing: &Typing, rope: &Rope, selection: &Selection, c: char) -> Typed {
    let opening = typing.bracket_close(c).is_some() || typing.is_quote(c);
    if !selection.is_empty() {
        return if opening { Typed::Wrap } else { Typed::Insert };
    }
    let next = pairs::char_after(rope, selection.head);
    if next == Some(c) && typing.bracket_close(c).is_none() {
        return Typed::StepOver;
    }
    if !opening {
        return Typed::Insert;
    }
    let open_site = next.is_none_or(|n| {
        n.is_whitespace() || typing.is_closing_bracket(n) || typing.is_quote(n) || ",;:".contains(n)
    });
    if !open_site {
        return Typed::Insert;
    }
    if typing.is_quote(c) {
        let prev = pairs::char_before(rope, selection.head);
        // `don't`, `"""`, and lifetimes in `&'a` and `<'a>`, none of which open a string.
        let word = prev.is_some_and(|p| p.is_alphanumeric() || p == c);
        let lifetime = c == '\'' && matches!(prev, Some('&' | '<'));
        if word || lifetime {
            return Typed::Insert;
        }
    }
    Typed::Pair
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::redundant_closure_for_method_calls,
        reason = "uniform `|e| e.command()` keeps the scenario table readable"
    )]

    use std::fmt::Write as _;

    use proptest::prelude::*;

    use super::*;

    /// Builds an editor from text with markers: `|` cursor, `{a}` forward
    /// selection, `<a>` reversed selection. The last marker is the newest.
    /// `«` and `»` stand for literal braces, which the markers would hide.
    pub(super) fn editor(marked: &str) -> Editor {
        let mut text = String::new();
        let mut items = Vec::new();
        let mut open = 0;
        for c in marked.chars() {
            match c {
                '|' => items.push(Selection::cursor(text.len())),
                '{' | '<' => open = text.len(),
                '}' => items.push(Selection::new(open, text.len())),
                '>' => items.push(Selection::new(text.len(), open)),
                '«' => text.push('{'),
                '»' => text.push('}'),
                _ => text.push(c),
            }
        }
        let mut editor = Editor::new(Buffer::new(&text));
        if !items.is_empty() {
            editor.selections.set(items);
        }
        editor
    }

    pub(super) fn render(editor: &Editor) -> String {
        let text = editor.buffer().rope().to_string();
        let mut marks: Vec<(usize, char)> = Vec::new();
        for s in editor.selections() {
            let range = s.range();
            if range.is_empty() {
                marks.push((range.start, '|'));
            } else if s.is_reversed() {
                marks.push((range.start, '<'));
                marks.push((range.end, '>'));
            } else {
                marks.push((range.start, '{'));
                marks.push((range.end, '}'));
            }
        }
        let mut out = String::new();
        for (index, c) in text.char_indices() {
            out.extend(marks.iter().filter(|(at, _)| *at == index).map(|m| m.1));
            out.push(match c {
                '{' => '«',
                '}' => '»',
                other => other,
            });
        }
        out.extend(
            marks
                .iter()
                .filter(|(at, _)| *at == text.len())
                .map(|m| m.1),
        );
        out
    }

    pub(super) fn run(marked: &str, command: impl FnOnce(&mut Editor)) -> String {
        let mut e = editor(marked);
        command(&mut e);
        render(&e)
    }

    fn plain(text: &str) -> ClipboardText {
        ClipboardText {
            text: text.to_owned(),
            line_mode: false,
            first_line_indent: None,
        }
    }

    /// Text copied from the middle of a line indented by `indent` columns.
    fn from_mid_line(text: &str, indent: usize) -> ClipboardText {
        ClipboardText {
            first_line_indent: Some(indent),
            ..plain(text)
        }
    }

    fn lines(text: &str) -> ClipboardText {
        ClipboardText {
            text: text.to_owned(),
            line_mode: true,
            first_line_indent: None,
        }
    }

    #[test]
    fn insert_at_cursor_and_replace_selection() {
        assert_eq!(run("ab|c", |e| e.insert("X")), "abX|c");
        assert_eq!(run("a{bc}d", |e| e.insert("X")), "aX|d");
        assert_eq!(run("a<bc>d", |e| e.insert("")), "a|d");
        assert_eq!(run("|", |e| e.insert("é😀")), "é😀|");
    }

    #[test]
    fn insert_multi_cursor() {
        assert_eq!(run("|a|b{c}", |e| e.insert("X")), "X|aX|bX|");
        let mut e = editor("a|b|c");
        e.insert("é");
        assert_eq!(e.buffer().rope().to_string(), "aébéc");
        assert_eq!(e.selections().newest().head, 6);
    }

    #[test]
    fn insert_normalizes_crlf() {
        let mut e = editor("|");
        e.insert("a\r\nb\rc");
        assert_eq!(e.buffer().rope().to_string(), "a\nb\nc");
        assert_eq!(render(&e), "a\nb\nc|");
    }

    #[test]
    fn reload_picks_up_external_changes_and_keeps_the_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(
            &path,
            "hello world
",
        )
        .unwrap();
        let mut e = Editor::open(&path).unwrap();
        e.set_cursor(6, false);
        let version = e.buffer().version();

        assert!(!e.reload(&path).unwrap(), "unchanged file is a no-op");
        assert_eq!(e.buffer().version(), version);

        std::fs::write(
            &path, "hello
",
        )
        .unwrap();
        assert!(e.reload(&path).unwrap());
        assert_eq!(
            e.buffer().rope().to_string(),
            "hello
"
        );
        assert!(e.buffer().version() > version);
        assert_eq!(e.selections().newest().head, 6);
        assert!(!e.is_dirty());
        e.undo();
        assert_eq!(
            e.buffer().rope().to_string(),
            "hello
",
            "reload clears the history"
        );
    }

    #[test]
    fn from_bytes_and_reload_from_bytes_mirror_the_disk_paths() {
        let path = Path::new("remote/f.txt");
        let mut e = Editor::from_bytes(b"hello world\r\n", path, None).unwrap();
        assert_eq!(e.buffer().rope().to_string(), "hello world\n");
        assert!(!e.is_dirty());
        assert_eq!(e.encode(), b"hello world\r\n");
        e.set_cursor(11, false);
        let version = e.buffer().version();

        assert!(!e.reload_from_bytes(b"hello world\r\n", path, None).unwrap());
        assert_eq!(e.buffer().version(), version);

        assert!(e.reload_from_bytes(b"hello\r\n", path, None).unwrap());
        assert_eq!(e.buffer().rope().to_string(), "hello\n");
        assert_eq!(e.selections().newest().head, 6, "cursor is clamped");
        assert!(!e.is_dirty());

        let error = e.reload_from_bytes(b"\xFF", path, None).unwrap_err();
        assert!(error.to_string().contains("f.txt"));
        assert_eq!(
            e.buffer().rope().to_string(),
            "hello\n",
            "failure keeps the text"
        );
    }

    #[test]
    fn mark_saved_and_unsaved_follow_an_external_save() {
        let mut e = Editor::from_bytes(b"a", Path::new("f"), None).unwrap();
        e.set_cursor(1, false);
        e.insert("b");
        assert!(e.is_dirty());
        assert_eq!(e.encode(), b"ab");
        e.mark_saved();
        assert!(!e.is_dirty());
        e.mark_unsaved();
        assert!(e.is_dirty());
    }

    #[test]
    fn apply_edits_keeps_cursors_and_undoes_at_once() {
        let mut e = editor("let a = 1;\nlet b = a|;");
        assert!(e.apply_edits(vec![
            Edit {
                range: 4..5,
                text: "value".to_owned(),
            },
            Edit {
                range: 19..20,
                text: "value".to_owned(),
            },
        ]));
        assert_eq!(render(&e), "let value = 1;\nlet b = value|;");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "let a = 1;\nlet b = a;");
        assert!(!e.apply_edits(vec![Edit {
            range: 3..99,
            text: String::new(),
        }]));
    }

    #[test]
    fn edits_at_one_place_are_made_in_the_order_given() {
        let mut e = editor("a b");
        let insert = |text: &str| Edit {
            range: 1..1,
            text: text.to_owned(),
        };
        assert!(e.apply_edits(vec![insert("x"), insert("y")]));
        assert_eq!(e.buffer().rope().to_string(), "axy b");
    }

    #[test]
    fn edits_with_typing_undo_together_with_it() {
        let mut e = editor("a| b");
        e.type_text("x");
        assert!(e.apply_edits_with_typing(vec![Edit {
            range: 3..4,
            text: "x".to_owned(),
        }]));
        assert_eq!(render(&e), "ax| x");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a b");

        // Edits of their own are a step of their own.
        let mut e = editor("a| b");
        e.type_text("x");
        assert!(e.apply_edits(vec![Edit {
            range: 3..4,
            text: "x".to_owned(),
        }]));
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ax b");
        assert!(!e.apply_edits_with_typing(vec![Edit {
            range: 3..99,
            text: String::new(),
        }]));
    }

    #[test]
    fn prepare_for_save_trims_and_ends_with_a_newline() {
        let mut e = editor("a  \nb\t|\nc");
        assert!(e.prepare_for_save(true, true));
        assert_eq!(e.buffer().rope().to_string(), "a\nb\nc\n");
        assert_eq!(render(&e), "a\nb|\nc\n");
        assert!(!e.prepare_for_save(true, true));
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a  \nb\t\nc");
    }

    #[test]
    fn crlf_files_stay_crlf_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, "a\r\nb\r\n").unwrap();
        let mut e = Editor::open(&path).unwrap();
        assert_eq!(e.buffer().rope().to_string(), "a\nb\n");
        assert!(!e.is_dirty());
        e.set_cursor(1, false);
        e.newline();
        assert!(e.is_dirty());
        e.save(&path).unwrap();
        assert!(!e.is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), b"a\r\n\r\nb\r\n");
    }

    #[test]
    fn typing_groups_into_one_undo_step() {
        let mut e = editor("|");
        for c in ["a", "b", "c"] {
            e.insert(c);
        }
        e.undo();
        assert_eq!(render(&e), "|");
        assert!(!e.buffer().can_undo());
        e.redo();
        assert_eq!(render(&e), "abc|");
    }

    #[test]
    fn motion_breaks_the_undo_group() {
        let mut e = editor("|");
        e.insert("a");
        e.move_cursors(Motion::Left, false);
        e.insert("b");
        e.undo();
        assert_eq!(render(&e), "|a");
        e.undo();
        assert_eq!(render(&e), "|");
    }

    #[test]
    fn replace_range_swaps_marked_text() {
        let mut e = editor("ab|\ncd");
        e.replace_range(0..2, "かな");
        assert_eq!(render(&e), "かな|\ncd");
        e.replace_range(0..6, "x");
        assert_eq!(render(&e), "x|\ncd");
    }

    #[test]
    fn replace_range_is_limited_to_the_line() {
        let mut e = editor("ab|\ncd");
        e.replace_range(1..100, "X");
        assert_eq!(render(&e), "aX|\ncd");
        let mut e = editor("a|\ncd");
        e.replace_range(0..1, "é");
        e.replace_range(2..2, "z");
        assert_eq!(e.buffer().rope().to_string(), "éz\ncd");
    }

    #[test]
    fn replace_range_keeps_other_cursors() {
        assert_eq!(
            run("a|b\nc|d", |e| e.replace_range(4..5, "XY")),
            "a|b\ncXY|"
        );
    }

    #[test]
    fn insert_at_drops_text_in_one_undo_step() {
        let mut e = editor("a|b\ncd");
        assert!(e.insert_at(3, "./x/y"));
        assert_eq!(render(&e), "ab\n./x/y|cd");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab\ncd");
        assert!(!e.insert_at(100, "z"));
    }

    #[test]
    fn insert_at_mending_writes_both_in_one_undo_step() {
        let mut e = editor(
            "[
 'a'

]",
        );
        assert!(e.insert_at_mending(7, " 'x',", Some((6, ","))));
        assert_eq!(
            render(&e),
            "[
 'a',
 'x',|
]"
        );
        e.undo();
        assert_eq!(
            e.buffer().rope().to_string(),
            "[
 'a'

]"
        );
        // A mend that is not before the text is left out.
        assert!(e.insert_at_mending(7, "z", Some((7, ","))));
        assert_eq!(
            e.buffer().rope().to_string(),
            "[
 'a'
z
]"
        );
    }

    #[test]
    fn newline_copies_indent_and_trims_trailing_blanks() {
        assert_eq!(run("  ab|", |e| e.newline()), "  ab\n  |");
        assert_eq!(run("  ab  |", |e| e.newline()), "  ab\n  |");
        assert_eq!(run("\tab|cd", |e| e.newline()), "\tab\n\t|cd");
        assert_eq!(run("    |", |e| e.newline()), "\n    |");
        assert_eq!(run("  |  ab", |e| e.newline()), "\n  |  ab");
        assert_eq!(run("|", |e| e.newline()), "\n|");
        assert_eq!(run("a{bc}d", |e| e.newline()), "a\n|d");
    }

    #[test]
    fn newline_multi_cursor_and_undo() {
        let mut e = editor(" a| b|");
        e.newline();
        assert_eq!(render(&e), " a\n | b\n |");
        e.undo();
        assert_eq!(render(&e), " a| b|");
    }

    #[test]
    fn newline_is_its_own_undo_step() {
        let mut e = editor("|");
        e.insert("a");
        e.newline();
        e.insert("b");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a\n");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a");
    }

    #[test]
    fn backspace_single_and_selection() {
        assert_eq!(run("ab|c", |e| e.backspace()), "a|c");
        assert_eq!(run("|abc", |e| e.backspace()), "|abc");
        assert_eq!(run("a{bc}d", |e| e.backspace()), "a|d");
        assert_eq!(run("é😀|", |e| e.backspace()), "é|");
        assert_eq!(run("e\u{301}|x", |e| e.backspace()), "|x");
        assert_eq!(run("a\n|b", |e| e.backspace()), "a|b");
    }

    #[test]
    fn backspace_in_indent_goes_to_previous_tab_stop() {
        assert_eq!(run("      |x", |e| e.backspace()), "    |x");
        assert_eq!(run("    |x", |e| e.backspace()), "|x");
        assert_eq!(run(" |x", |e| e.backspace()), "|x");
        assert_eq!(run("a   |x", |e| e.backspace()), "a  |x");
        assert_eq!(run("\t|x", |e| e.backspace()), "|x");
        let mut e = editor("      |x");
        e.settings_mut().insert_spaces = false;
        e.backspace();
        assert_eq!(render(&e), "     |x");
    }

    #[test]
    fn backspace_multi_cursor() {
        assert_eq!(run("  |  |  x", |e| e.backspace()), "|  x");
        assert_eq!(run("a|b|c", |e| e.backspace()), "|c");
        assert_eq!(run("ab|c\nde|f", |e| e.backspace()), "a|c\nd|f");
    }

    #[test]
    fn delete_forward() {
        assert_eq!(run("a|bc", |e| e.delete()), "a|c");
        assert_eq!(run("abc|", |e| e.delete()), "abc|");
        assert_eq!(run("a{b}c", |e| e.delete()), "a|c");
        assert_eq!(run("a|\nb", |e| e.delete()), "a|b");
        assert_eq!(run("|😀x", |e| e.delete()), "|x");
        assert_eq!(run("|a|b|c", |e| e.delete()), "|");
        assert_eq!(run("|", |e| e.delete()), "|");
    }

    #[test]
    fn delete_words() {
        assert_eq!(run("foo bar|", |e| e.delete_word_left()), "foo |");
        assert_eq!(run("|foo bar", |e| e.delete_word_right()), "| bar");
        assert_eq!(run("|", |e| e.delete_word_left()), "|");
        assert_eq!(run("|", |e| e.delete_word_right()), "|");
        assert_eq!(run("a{b}c", |e| e.delete_word_left()), "a|c");
        assert_eq!(
            run("one tw|o\nthree fo|ur", |e| e.delete_word_left()),
            "one |o\nthree |ur"
        );
        assert_eq!(run("héllo| wörld", |e| e.delete_word_left()), "| wörld");
    }

    #[test]
    fn tab_inserts_to_next_stop() {
        assert_eq!(run("|", |e| e.tab()), "    |");
        assert_eq!(run("ab|", |e| e.tab()), "ab  |");
        assert_eq!(run("abcd|", |e| e.tab()), "abcd    |");
        assert_eq!(run("a|b|", |e| e.tab()), "a   |b  |");
        assert_eq!(run("a{bc}d", |e| e.tab()), "a   |d");
        assert_eq!(run("😀|", |e| e.tab()), "😀  |");
    }

    #[test]
    fn tab_with_tab_characters_and_width() {
        let mut e = editor("a|");
        e.settings_mut().insert_spaces = false;
        e.tab();
        assert_eq!(render(&e), "a\t|");
        let mut e = editor("a|");
        e.settings_mut().tab_width = 2;
        e.tab();
        assert_eq!(render(&e), "a |");
    }

    #[test]
    fn tab_indents_multiline_selection() {
        assert_eq!(run("{a\nb\n\nc}", |e| e.tab()), "    {a\n    b\n\n    c}");
        assert_eq!(run("a{b\nc}d", |e| e.tab()), "    a{b\n    c}d");
        assert_eq!(run("{a\nb\n}c", |e| e.tab()), "    {a\n    b\n}c");
        let mut e = editor("{a\nb}");
        e.settings_mut().insert_spaces = false;
        e.tab();
        assert_eq!(render(&e), "\t{a\n\tb}");
    }

    #[test]
    fn outdent_removes_one_level() {
        assert_eq!(run("      a|", |e| e.outdent()), "  a|");
        assert_eq!(run("  a|", |e| e.outdent()), "a|");
        assert_eq!(run("\ta|", |e| e.outdent()), "a|");
        assert_eq!(run("a|", |e| e.outdent()), "a|");
        assert_eq!(run("    {a\n  b\nc}", |e| e.outdent()), "{a\nb\nc}");
        assert_eq!(run("|  a", |e| e.outdent()), "|a");
        assert_eq!(run("  |a", |e| e.outdent()), "|a");
        assert_eq!(run("é|", |e| e.outdent()), "é|");
    }

    #[test]
    fn indent_undoes_in_one_step() {
        let mut e = editor("{a\nb}");
        e.tab();
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a\nb");
        assert!(!e.buffer().can_undo());
    }

    #[test]
    fn move_cursors_delegates() {
        assert_eq!(
            run("a|bc", |e| e.move_cursors(Motion::Right, false)),
            "ab|c"
        );
        assert_eq!(
            run("a|bc", |e| e.move_cursors(Motion::Right, true)),
            "a{b}c"
        );
        assert_eq!(
            run("a|b\ncd", |e| e.move_cursors(Motion::Down, false)),
            "ab\nc|d"
        );
        assert_eq!(
            run("a|b", |e| e.move_cursors(Motion::LineEnd, false)),
            "ab|"
        );
    }

    #[test]
    fn set_cursor_collapses_and_extends() {
        assert_eq!(run("|a|b{cd}", |e| e.set_cursor(1, false)), "a|bcd");
        assert_eq!(run("a|bcd", |e| e.set_cursor(3, true)), "a{bc}d");
        assert_eq!(run("a{bc}d", |e| e.set_cursor(0, true)), "<a>bcd");
        assert_eq!(run("é|", |e| e.set_cursor(100, false)), "é|");
        assert_eq!(run("éa|", |e| e.set_cursor(1, false)), "|éa");
    }

    #[test]
    fn restored_selections_fit_the_text_and_keep_the_newest() {
        let mut e = editor("éa|bc");
        e.restore_selections(&[(0, 3), (4, 100), (1, 1)], 0);
        // The offset inside "é" moves back, the one past the end to the end.
        assert_eq!(render(&e), "{éa}b{c}");
        assert_eq!(e.selections().newest().range(), 0..3);
        e.restore_selections(&[(4, 4), (0, 0)], 7);
        assert_eq!(e.selections().len(), 2);
        assert_eq!(e.selections().newest().head, 0);
        e.restore_selections(&[], 0);
        assert_eq!(e.selections().len(), 2);
    }

    #[test]
    fn add_cursor_and_select_word() {
        let mut e = editor("ab|cd");
        e.add_cursor(4);
        assert_eq!(render(&e), "ab|cd|");
        assert_eq!(e.selections().newest().head, 4);
        assert_eq!(run("foo b|ar", |e| e.select_word_at(6)), "foo {bar}");
        assert_eq!(run("|", |e| e.select_word_at(0)), "|");
        assert_eq!(run("|", |e| e.select_word_at(50)), "|");
    }

    #[test]
    fn select_line_includes_break() {
        assert_eq!(run("a|\nb\nc", |e| e.select_line(0)), "{a\n}b\nc");
        assert_eq!(run("a|\nb\nc", |e| e.select_line(2)), "a\nb\n{c}");
        assert_eq!(run("a|\nb", |e| e.select_line(99)), "a\n{b}");
        assert_eq!(run("|", |e| e.select_line(0)), "|");
    }

    #[test]
    fn select_all_covers_text() {
        assert_eq!(run("a|b😀", |e| e.select_all()), "{ab😀}");
        assert_eq!(run("|", |e| e.select_all()), "|");
    }

    #[test]
    fn cursors_above_and_below() {
        assert_eq!(run("ab\ncd|\nef", |e| e.add_cursor_above()), "ab|\ncd|\nef");
        assert_eq!(run("ab\ncd|\nef", |e| e.add_cursor_below()), "ab\ncd|\nef|");
        assert_eq!(run("a|b", |e| e.add_cursor_above()), "a|b");
        assert_eq!(run("a|b", |e| e.add_cursor_below()), "a|b");
        assert_eq!(
            run("abc\nd|\nxyz", |e| e.add_cursor_above()),
            "a|bc\nd|\nxyz"
        );
    }

    #[test]
    fn repeated_cursor_adding_extends_the_column() {
        let mut e = editor("a\nb\nc|\nd");
        e.add_cursor_above();
        e.add_cursor_above();
        assert_eq!(render(&e), "a|\nb|\nc|\nd");
        e.add_cursor_below();
        assert_eq!(render(&e), "a|\nb|\nc|\nd|");
        e.add_cursor_below();
        assert_eq!(render(&e), "a|\nb|\nc|\nd|");
    }

    fn corner(row: usize, column: usize) -> BoxCorner {
        BoxCorner { row, column }
    }

    #[test]
    fn a_box_selects_one_range_per_line() {
        let mut e = editor("abcd\nefgh\nij\nklmn");
        e.select_box(corner(0, 1), corner(3, 3));
        assert_eq!(render(&e), "a{bc}d\ne{fg}h\ni{j}\nk{lm}n");
        assert_eq!(e.selections().newest().range(), 14..16);
    }

    #[test]
    fn typing_deleting_and_pasting_act_on_every_line_of_a_box() {
        let mut e = editor("abcd\nefgh\nijkl");
        e.select_box(corner(0, 1), corner(2, 3));
        e.insert("-");
        assert_eq!(render(&e), "a-|d\ne-|h\ni-|l");
        e.backspace();
        assert_eq!(render(&e), "a|d\ne|h\ni|l");
        e.paste(&plain("1\n2\n3"));
        assert_eq!(render(&e), "a1|d\ne2|h\ni3|l");
        e.undo();
        assert_eq!(render(&e), "a|d\ne|h\ni|l");
    }

    #[test]
    fn a_zero_width_box_pastes_a_column() {
        let mut e = editor("ab\nc\nde");
        e.select_box(corner(0, 5), corner(2, 5));
        assert_eq!(render(&e), "ab|\nc|\nde|");
        e.paste(&plain("x\ny\nz"));
        assert_eq!(render(&e), "abx|\ncy|\ndez|");
    }

    #[test]
    fn arrow_keys_grow_a_box_past_short_lines_and_back() {
        let mut e = editor("abcd\nef\ngh|ij");
        e.extend_box(-1, 0);
        assert_eq!(render(&e), "abcd\nef|\ngh|ij");
        e.extend_box(-1, 0);
        assert_eq!(render(&e), "ab|cd\nef|\ngh|ij");
        e.extend_box(0, 1);
        assert_eq!(render(&e), "ab{c}d\nef|\ngh{i}j");
        e.extend_box(1, -1);
        assert_eq!(render(&e), "abcd\nef|\ngh|ij");
        e.extend_box(0, -1);
        assert_eq!(render(&e), "abcd\ne<f>\ng<h>ij");
    }

    #[test]
    fn extending_after_other_selections_starts_a_new_box_at_the_cursor() {
        let mut e = editor(
            "abcd
efgh",
        );
        e.extend_box(0, 2);
        assert_eq!(
            render(&e),
            "{ab}cd
efgh"
        );
        e.set_cursor(6, false);
        e.extend_box(-1, 0);
        assert_eq!(
            render(&e),
            "a|bcd
e|fgh"
        );
    }

    #[test]
    fn select_next_occurrence_word_then_matches() {
        let mut e = editor("foo bar foo baz foo");
        e.set_cursor(1, false);
        e.select_next_occurrence();
        assert_eq!(render(&e), "{foo} bar foo baz foo");
        e.select_next_occurrence();
        assert_eq!(render(&e), "{foo} bar {foo} baz foo");
        e.select_next_occurrence();
        assert_eq!(render(&e), "{foo} bar {foo} baz {foo}");
        e.select_next_occurrence();
        assert_eq!(render(&e), "{foo} bar {foo} baz {foo}");
        assert_eq!(e.selections().len(), 3);
    }

    #[test]
    fn select_next_occurrence_wraps() {
        let mut e = editor("foo x {foo}");
        e.select_next_occurrence();
        assert_eq!(render(&e), "{foo} x {foo}");
        assert_eq!(e.selections().newest().range(), 0..3);
        assert_eq!(run("é|é é", |e| e.select_next_occurrence()), "{éé} é");
    }

    #[test]
    fn select_next_occurrence_noops() {
        assert_eq!(run("a\n|\nb", |e| e.select_next_occurrence()), "a\n|\nb");
        assert_eq!(run("{ab}", |e| e.select_next_occurrence()), "{ab}");
    }

    #[test]
    fn duplicate_lines_cases() {
        assert_eq!(run("a|b\ncd", |e| e.duplicate_lines()), "ab\na|b\ncd");
        assert_eq!(run("ab\nc|d", |e| e.duplicate_lines()), "ab\ncd\nc|d");
        assert_eq!(
            run("{ab\ncd}\nef", |e| e.duplicate_lines()),
            "ab\ncd\n{ab\ncd}\nef"
        );
        assert_eq!(run("|", |e| e.duplicate_lines()), "\n|");
        assert_eq!(run("a|\nb|", |e| e.duplicate_lines()), "a\nb\na|\nb|");
        assert_eq!(run("é|\n", |e| e.duplicate_lines()), "é\né|\n");
        assert_eq!(run("{ab\n}cd", |e| e.duplicate_lines()), "ab\n{ab\n}cd");
        assert_eq!(run("a|\nb\nc|", |e| e.duplicate_lines()), "a\na|\nb\nc\nc|");
    }

    #[test]
    fn duplicate_lines_undo() {
        let mut e = editor("a|b\ncd");
        e.duplicate_lines();
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab\ncd");
        assert!(!e.buffer().can_undo());
    }

    #[test]
    fn delete_lines_cases() {
        assert_eq!(run("a|b\ncd\nef", |e| e.delete_lines()), "|cd\nef");
        assert_eq!(run("ab\nc|d\nef", |e| e.delete_lines()), "ab\n|ef");
        assert_eq!(run("ab\ncd\ne|f", |e| e.delete_lines()), "ab\n|cd");
        assert_eq!(run("a|b", |e| e.delete_lines()), "|");
        assert_eq!(run("|", |e| e.delete_lines()), "|");
        assert_eq!(run("{ab\ncd}\nef", |e| e.delete_lines()), "|ef");
        assert_eq!(run("a|\nb\nc|\nd", |e| e.delete_lines()), "|b\n|d");
        assert_eq!(run("ab\ncd\n|", |e| e.delete_lines()), "ab\n|cd");
    }

    #[test]
    fn delete_lines_undo_restores_cursor() {
        let mut e = editor("ab\nc|d\nef");
        e.delete_lines();
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab\ncd\nef");
        assert_eq!(
            render(&e),
            "ab
c|d
ef"
        );
    }

    #[test]
    fn move_lines_up_and_down() {
        assert_eq!(run("ab\nc|d", |e| e.move_lines_up()), "c|d\nab");
        assert_eq!(run("a|b\ncd", |e| e.move_lines_down()), "cd\na|b");
        assert_eq!(run("a|b\ncd", |e| e.move_lines_up()), "a|b\ncd");
        assert_eq!(run("ab\nc|d", |e| e.move_lines_down()), "ab\nc|d");
        assert_eq!(run("|", |e| e.move_lines_up()), "|");
        assert_eq!(run("|", |e| e.move_lines_down()), "|");
        assert_eq!(run("a\n{b\nc}\nd", |e| e.move_lines_up()), "{b\nc}\na\nd");
        assert_eq!(run("a\n{b\nc}\nd", |e| e.move_lines_down()), "a\nd\n{b\nc}");
        assert_eq!(run("é\n😀|", |e| e.move_lines_up()), "😀|\né");
        assert_eq!(run("a\n{b\n}c\nd", |e| e.move_lines_up()), "{b\n}a\nc\nd");
    }

    #[test]
    fn move_lines_multi_cursor() {
        assert_eq!(run("a\nb|\nc\nd|", |e| e.move_lines_up()), "b|\na\nd|\nc");
        assert_eq!(run("|a\nb\n|c\nd", |e| e.move_lines_down()), "b\n|a\nd\n|c");
        assert_eq!(run("|a\nb\n|c", |e| e.move_lines_down()), "b\n|a\n|c");
    }

    #[test]
    fn move_lines_undo() {
        let mut e = editor("ab\nc|d");
        e.move_lines_up();
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab\ncd");
    }

    #[test]
    fn toggle_comment_adds_at_minimum_indent() {
        assert_eq!(run("a|b", |e| e.toggle_line_comment("// ")), "// a|b");
        assert_eq!(
            run("{  a\n    b\n\n  c}", |e| e.toggle_line_comment("// ")),
            "{  // a\n  //   b\n\n  // c}"
        );
        assert_eq!(run("|", |e| e.toggle_line_comment("// ")), "|");
        assert_eq!(run("  |", |e| e.toggle_line_comment("// ")), "  |");
    }

    #[test]
    fn toggle_comment_removes_when_all_commented() {
        assert_eq!(run("// a|b", |e| e.toggle_line_comment("// ")), "a|b");
        assert_eq!(run("//a|b", |e| e.toggle_line_comment("// ")), "a|b");
        assert_eq!(
            run("{  // a\n\n  //b}", |e| e.toggle_line_comment("// ")),
            "{  a\n\n  b}"
        );
        assert_eq!(
            run("é // x|", |e| e.toggle_line_comment("// ")),
            "// é // x|"
        );
    }

    #[test]
    fn toggle_comment_mixed_lines_comments_everything() {
        assert_eq!(
            run("{// a\nb\n  // c}", |e| e.toggle_line_comment("// ")),
            "// {// a\n// b\n//   // c}"
        );
    }

    #[test]
    fn toggle_comment_undo_is_one_step() {
        let mut e = editor("{a\nb}");
        e.toggle_line_comment("# ");
        assert_eq!(e.buffer().rope().to_string(), "# a\n# b");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a\nb");
        assert!(!e.buffer().can_undo());
    }

    #[test]
    fn copy_selection_and_lines() {
        assert_eq!(editor("a{bc}d").copy(), from_mid_line("bc", 0));
        assert_eq!(editor("a{b}c|d{e}").copy(), from_mid_line("b\ne", 0));
        assert_eq!(editor("ab|\ncd").copy(), lines("ab\n"));
        assert_eq!(editor("a|b\nc\nd|e").copy(), lines("ab\nde\n"));
        assert_eq!(editor("|a|b\nc").copy(), lines("ab\n"));
        assert_eq!(editor("|").copy(), lines("\n"));
    }

    #[test]
    fn cut_removes_what_was_copied() {
        let mut e = editor("a{bc}d");
        assert_eq!(e.cut(), from_mid_line("bc", 0));
        assert_eq!(render(&e), "a|d");
        let mut e = editor("ab\nc|d\nef");
        assert_eq!(e.cut(), lines("cd\n"));
        assert_eq!(render(&e), "ab\n|ef");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab\ncd\nef");
    }

    #[test]
    fn cut_keeps_empty_cursors_next_to_selections() {
        let mut e = editor("{ab}c|d");
        e.cut();
        assert_eq!(render(&e), "|c|d");
    }

    #[test]
    fn paste_plain_text() {
        assert_eq!(run("a|b", |e| e.paste(&plain("XY"))), "aXY|b");
        assert_eq!(run("a{b}c", |e| e.paste(&plain("XY"))), "aXY|c");
        assert_eq!(run("a|b|", |e| e.paste(&plain("XY"))), "aXY|bXY|");
        assert_eq!(run("|", |e| e.paste(&plain("1\r\n2"))), "1\n2|");
        assert_eq!(run("a|", |e| e.paste(&plain(""))), "a|");
    }

    #[test]
    fn paste_distributes_lines_over_cursors() {
        assert_eq!(
            run("a|\nb|\nc|", |e| e.paste(&plain("1\n2\n3"))),
            "a1|\nb2|\nc3|"
        );
        assert_eq!(
            run("a|\nb|\nc|", |e| e.paste(&plain("1\n2"))),
            "a1\n2|\nb1\n2|\nc1\n2|"
        );
    }

    #[test]
    fn paste_line_mode_goes_above_cursor_line() {
        assert_eq!(run("a|b\ncd", |e| e.paste(&lines("X\n"))), "X\na|b\ncd");
        assert_eq!(run("ab\nc|d", |e| e.paste(&lines("X\n"))), "ab\nX\nc|d");
        assert_eq!(run("|", |e| e.paste(&lines("X"))), "X\n|");
        assert_eq!(run("a|\nb|", |e| e.paste(&lines("X\n"))), "X\na|\nX\nb|");
        assert_eq!(run("a|\nb|", |e| e.paste(&lines("X\nY\n"))), "X\na|\nY\nb|");
        assert_eq!(run("a|b|", |e| e.paste(&lines("X\n"))), "X\nX\na|b|");
    }

    #[test]
    fn paste_line_mode_over_selection_is_plain() {
        assert_eq!(run("a{b}c", |e| e.paste(&lines("X\n"))), "aX\n|c");
    }

    #[test]
    fn copy_paste_round_trip_of_lines() {
        let mut e = editor("a|b\ncd");
        let clip = e.copy();
        e.move_cursors(Motion::Down, false);
        e.paste(&clip);
        assert_eq!(e.buffer().rope().to_string(), "ab\nab\ncd");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab\ncd");
    }

    #[test]
    fn paste_is_a_separate_undo_step() {
        let mut e = editor("|");
        e.insert("a");
        e.paste(&plain("b"));
        e.insert("c");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "ab");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a");
    }

    fn smart(marked: &str, clip: &ClipboardText) -> String {
        run(marked, |e| e.paste_indented(clip))
    }

    #[test]
    fn smart_paste_moves_a_block_to_the_indent_of_the_cursor() {
        let block = plain("if ready:\n    run()\ndone()");
        assert_eq!(
            smart("def f():\n    |\n", &block),
            "def f():\n    if ready:\n        run()\n    done()|\n"
        );
        // At column zero nothing moves.
        assert_eq!(smart("|", &block), "if ready:\n    run()\ndone()|");
        // After text, the first line stays where the cursor is and the rest follows the line.
        assert_eq!(
            smart("    x = |", &plain("call(\n    1,\n)")),
            "    x = call(\n        1,\n    )|"
        );
    }

    #[test]
    fn smart_paste_turns_indentation_into_the_style_of_the_file() {
        let block = plain("a:\n\tb\n        c");
        assert_eq!(smart("  |", &block), "  a:\n      b\n          c|");
        let mut tabs = editor("\t\t|");
        tabs.settings_mut().insert_spaces = false;
        tabs.paste_indented(&block);
        assert_eq!(render(&tabs), "\t\ta:\n\t\t\tb\n\t\t\t\tc|");
    }

    #[test]
    fn smart_paste_follows_a_first_line_copied_from_the_middle_of_a_line() {
        let mut source = editor("    let x = <call(\n        arg,\n    )>;");
        let clip = source.copy();
        assert_eq!(clip.first_line_indent, Some(4));
        let at = |marked: &str| smart(marked, &clip);
        assert_eq!(
            at("        let y = |;"),
            "        let y = call(\n            arg,\n        )|;"
        );
        // Whole lines copied from the start of a line know nothing of the sort.
        source = editor("    <one\n    two>");
        assert_eq!(source.copy().first_line_indent, None);
    }

    #[test]
    fn undoing_a_smart_paste_first_leaves_the_paste_as_it_was_copied() {
        let mut e = editor("    |");
        e.paste_indented(&plain("a\n  b"));
        assert_eq!(e.buffer().rope().to_string(), "    a\n      b");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "    a\n  b");
        assert_eq!(render(&e), "    a\n  b|");
        e.undo();
        assert_eq!(render(&e), "    |");
        e.redo();
        e.redo();
        assert_eq!(e.buffer().rope().to_string(), "    a\n      b");
    }

    #[test]
    fn smart_paste_with_nothing_to_move_is_one_step() {
        let mut e = editor("|");
        e.insert("x");
        e.paste_indented(&plain("a\nb"));
        assert_eq!(e.buffer().rope().to_string(), "xa\nb");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "x");
    }

    #[test]
    fn smart_paste_keeps_handing_one_line_to_each_cursor() {
        assert_eq!(
            smart("    a|\n    b|\n    c|", &plain("1\n2\n3")),
            "    a1|\n    b2|\n    c3|"
        );
        // Without as many lines as cursors every cursor gets the whole text at its own indent.
        assert_eq!(
            smart("  a|\n        b|", &plain("x\n  y\n  z")),
            "  ax\n    y\n    z|\n        bx\n          y\n          z|"
        );
    }

    #[test]
    fn smart_paste_of_whole_lines_takes_the_indent_of_the_line_it_goes_above() {
        let lines = lines("            deep();\n            deeper();\n");
        assert_eq!(
            smart("a\n    b|\nc", &lines),
            "a\n    deep();\n    deeper();\n    b|\nc"
        );
        assert_eq!(smart("a\n    b|\nc", &plain("x")), "a\n    bx|\nc");
    }

    fn format(e: &mut Editor, from: &str, to: &str) {
        let at = e
            .buffer()
            .rope()
            .to_string()
            .find(from)
            .expect("text to format");
        let edit = Edit {
            range: at..at + from.len(),
            text: to.to_owned(),
        };
        assert!(e.apply_edits_joined(vec![edit]));
    }

    #[test]
    fn formatting_what_was_pasted_joins_the_step_of_the_paste() {
        // The moving of the paste and its formatting are one step; the paste is the one before.
        let mut e = editor("    |");
        e.paste_indented(&plain("a ;\n  b ;"));
        format(&mut e, "a ;", "a;");
        format(&mut e, "b ;", "b;");
        assert_eq!(e.buffer().rope().to_string(), "    a;\n      b;");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "    a ;\n  b ;");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "    ");
        // A paste with nothing to move is one step, with its formatting.
        let mut e = editor("|");
        e.insert("x");
        e.paste_indented(&plain("a ;"));
        format(&mut e, "a ;", "a;");
        assert_eq!(e.buffer().rope().to_string(), "xa;");
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "x");
    }

    #[test]
    fn joined_edits_keep_the_cursor_and_redo_with_the_step() {
        let mut e = editor("|");
        e.paste(&plain("a ;"));
        format(&mut e, "a ;", "a;");
        assert_eq!(render(&e), "a;|");
        e.undo();
        e.redo();
        assert_eq!(e.buffer().rope().to_string(), "a;");
    }

    #[test]
    fn joined_edits_do_not_hide_themselves_in_a_saved_state() {
        let mut e = editor("|");
        e.paste(&plain("a ;"));
        e.mark_saved();
        format(&mut e, "a ;", "a;");
        // The text differs from what was saved, and one undo goes back to it.
        assert!(e.buffer().is_dirty());
        e.undo();
        assert_eq!(e.buffer().rope().to_string(), "a ;");
        assert!(!e.buffer().is_dirty());
    }

    #[test]
    fn a_cursor_inside_the_indentation_goes_by_the_part_before_it() {
        assert_eq!(
            smart("    |    x", &plain("a\n  b")),
            "    a\n      b|    x"
        );
        assert_eq!(smart("|    x", &plain("a\n  b")), "a\n  b|    x");
    }

    #[test]
    fn undo_restores_cursor_and_selection() {
        let mut e = editor("a{bc}d");
        e.insert("X");
        e.undo();
        assert_eq!(render(&e), "a{bc}d");
        e.redo();
        assert_eq!(render(&e), "aX|d");
        let mut e = editor("ab|c");
        e.insert("X");
        e.undo();
        assert_eq!(render(&e), "ab|c");
    }

    #[test]
    fn undo_puts_the_cursor_back_after_deleting() {
        let mut e = editor("ab|c");
        e.backspace();
        assert_eq!(render(&e), "a|c");
        e.undo();
        assert_eq!(render(&e), "ab|c");
        let mut e = editor("a|bc");
        e.delete();
        e.undo();
        assert_eq!(render(&e), "a|bc");
    }

    #[test]
    fn undo_of_a_typing_group_returns_to_its_start() {
        let mut e = editor("x|");
        for ch in ["a", "b", "c"] {
            e.insert(ch);
        }
        e.undo();
        assert_eq!(render(&e), "x|");
    }

    #[test]
    fn undo_and_redo_without_history_do_nothing() {
        let mut e = editor("a|b");
        e.undo();
        e.redo();
        assert_eq!(render(&e), "a|b");
    }

    /// A second editor over the text of `first`, with its cursor at `at`.
    fn sharing(first: &Editor, at: usize) -> Editor {
        let mut second = first.share();
        second.set_cursor(at, false);
        second
    }

    #[test]
    fn editors_that_share_see_the_same_text() {
        let a = editor("ab|cd");
        let b = a.share();
        assert!(a.shares_text_with(&b));
        assert!(!a.shares_text_with(&editor("abcd")));
        assert_eq!(a.sharers(), 2);
        drop(b);
        assert_eq!(a.sharers(), 1);
        // A clone is a copy, not another view.
        assert!(!a.shares_text_with(&a.clone()));
    }

    #[test]
    fn an_edit_shifts_the_cursors_of_the_other_editor() {
        let mut a = editor("ab|cd");
        let mut b = sharing(&a, 4);
        a.insert("XY");
        assert_eq!(render(&a), "abXY|cd");
        // Nothing moved the other cursor yet; following does.
        assert_eq!(b.selections().newest().head, 4);
        assert!(b.follow());
        assert_eq!(render(&b), "abXYcd|");
        // Following again has nothing to do.
        assert!(!b.follow());
    }

    #[test]
    fn a_cursor_before_the_edit_stays_and_one_inside_goes_to_its_end() {
        let mut a = editor("ab|cdef");
        let mut before = sharing(&a, 1);
        let mut inside = sharing(&a, 4);
        a.set_cursor(5, true);
        a.insert("Z");
        assert_eq!(render(&a), "abZ|f");
        assert!(before.follow() && inside.follow());
        assert_eq!(render(&before), "a|bZf");
        assert_eq!(render(&inside), "abZ|f");
    }

    #[test]
    fn selections_follow_several_edits_in_order() {
        let mut a = editor("|one two three");
        let mut b = sharing(&a, 8);
        a.insert(">> ");
        a.move_cursors(Motion::LineEnd, false);
        a.insert(" <<");
        assert_eq!(a.buffer().rope().to_string(), ">> one two three <<");
        assert!(b.follow());
        assert_eq!(b.selections().newest().head, 11);
    }

    #[test]
    fn selections_follow_undo_and_redo_made_elsewhere() {
        let mut a = editor("ab|cd");
        let mut b = sharing(&a, 4);
        a.insert("XY");
        b.follow();
        a.undo();
        assert!(b.follow());
        assert_eq!(render(&b), "abcd|");
        a.redo();
        assert!(b.follow());
        assert_eq!(render(&b), "abXYcd|");
    }

    #[test]
    fn the_undo_history_and_the_dirty_state_are_shared() {
        let mut a = editor("ab|cd");
        let mut b = sharing(&a, 4);
        assert!(!a.is_dirty() && !b.is_dirty());
        a.insert("X");
        assert!(b.is_dirty());
        // Undoing through the other editor takes back the edit.
        b.follow();
        b.undo();
        assert_eq!(a.buffer().rope().to_string(), "abcd");
        assert!(!a.is_dirty() && !b.is_dirty());
        // A save through one marks both.
        a.follow();
        a.insert("Y");
        assert!(b.is_dirty());
        b.mark_saved();
        assert!(!a.is_dirty());
    }

    #[test]
    fn typing_in_another_editor_starts_a_step_of_its_own() {
        let mut a = editor("|");
        let mut b = sharing(&a, 0);
        a.insert("x");
        b.follow();
        // Typed straight after, which would otherwise join the step of the first editor.
        b.insert("y");
        assert_eq!(a.buffer().rope().to_string().len(), 2);
        b.undo();
        assert_eq!(a.buffer().rope().to_string(), "x");
        a.follow();
        a.undo();
        assert_eq!(render(&a), "|");
    }

    #[test]
    fn typing_in_the_same_editor_still_joins_its_step() {
        let mut a = editor("|");
        let mut b = sharing(&a, 0);
        a.insert("x");
        b.follow();
        a.insert("y");
        a.undo();
        assert_eq!(a.buffer().rope().to_string(), "");
        assert!(b.follow());
    }

    #[test]
    fn undo_puts_back_the_cursors_only_of_the_editor_that_made_the_step() {
        // A reversed selection is deleted, then the deletion is undone.
        let mut a = editor("a<bc>d");
        let mut b = sharing(&a, 0);
        a.backspace();
        b.follow();
        b.undo();
        // The other editor is put around the restored text...
        assert_eq!(render(&b), "a{bc}d");
        a.follow();
        a.redo();
        b.follow();
        a.undo();
        // ... and the one that made the step gets its selection back.
        assert_eq!(render(&a), "a<bc>d");
    }

    #[test]
    fn a_reload_keeps_the_cursors_of_every_editor_in_the_text() {
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "long text here").expect("written");
        let mut a = Editor::open(&path).expect("loaded");
        let mut b = a.share();
        b.set_cursor(14, false);
        std::fs::write(&path, "short").expect("written");
        assert!(a.reload(&path).expect("reloaded"));
        // The log of changes does not cover a reload: the cursor is clamped.
        assert!(b.follow());
        assert_eq!(b.selections().newest().head, 5);
    }

    #[test]
    fn editors_keep_their_own_selections_and_settings() {
        let mut a = editor("a|b");
        let mut b = a.share();
        b.set_cursor(0, false);
        b.settings_mut().tab_width = 2;
        assert_eq!(render(&a), "a|b");
        assert_eq!(a.settings().tab_width, 4);
        a.select_all();
        assert_eq!(render(&b), "|ab");
    }

    #[test]
    fn undo_multi_cursor_insert() {
        let mut e = editor("a|b|c");
        e.insert("X");
        e.undo();
        assert_eq!(render(&e), "a|b|c");
    }

    #[test]
    fn cursor_point_counts_characters() {
        let e = editor("ab\n😀é|x");
        assert_eq!(e.cursor_point(), Point { row: 1, column: 2 });
        assert_eq!(editor("|").cursor_point(), Point { row: 0, column: 0 });
    }

    #[test]
    fn empty_document_commands_do_not_panic() {
        let mut e = editor("|");
        e.backspace();
        e.delete();
        e.delete_word_left();
        e.delete_word_right();
        e.outdent();
        e.delete_lines();
        e.move_lines_up();
        e.move_lines_down();
        e.toggle_line_comment("// ");
        e.select_next_occurrence();
        e.add_cursor_above();
        e.add_cursor_below();
        e.undo();
        e.redo();
        assert_eq!(e.buffer().len(), 0);
        assert_eq!(e.copy(), lines("\n"));
    }

    /// Types `input` one character at a time, as the keyboard would.
    fn typed(marked: &str, input: &str) -> String {
        run(marked, |e| {
            for c in input.chars() {
                e.type_text(&c.to_string());
            }
        })
    }

    fn query(text: &str) -> FindQuery {
        FindQuery {
            text: text.to_owned(),
            case_sensitive: true,
            ..FindQuery::default()
        }
    }

    fn regex_query(text: &str) -> FindQuery {
        FindQuery {
            regex: true,
            ..query(text)
        }
    }

    fn found(e: &Editor, query: &FindQuery) -> Vec<Range<usize>> {
        e.find_all(query).unwrap()
    }

    // Find and replace

    #[test]
    fn find_all_literal_is_escaped() {
        let e = editor("a.b a+b axb|");
        assert_eq!(found(&e, &query("a.b")), vec![0..3]);
        assert_eq!(found(&e, &query("a+b")), vec![4..7]);
        assert_eq!(found(&e, &query("")), Vec::<Range<usize>>::new());
    }

    #[test]
    fn find_all_case_and_whole_word() {
        let e = editor("Foo foo FOO foobar _foo|");
        let insensitive = FindQuery {
            case_sensitive: false,
            ..query("foo")
        };
        assert_eq!(found(&e, &insensitive).len(), 5);
        assert_eq!(found(&e, &query("foo")), vec![4..7, 12..15, 20..23]);
        let words = FindQuery {
            whole_word: true,
            ..insensitive
        };
        assert_eq!(found(&e, &words), vec![0..3, 4..7, 8..11]);
    }

    #[test]
    fn whole_word_ignores_boundaries_on_symbol_edges() {
        let e = editor("f(x) f(y)|");
        let q = FindQuery {
            whole_word: true,
            ..query("f(")
        };
        assert_eq!(found(&e, &q), vec![0..2, 5..7]);
    }

    #[test]
    fn find_all_regex_and_errors() {
        let e = editor("a1 b22 c333|");
        assert_eq!(found(&e, &regex_query(r"\d+")), vec![1..2, 4..6, 8..11]);
        assert_eq!(found(&e, &regex_query("x*")), Vec::<Range<usize>>::new());
        let error = e.find_all(&regex_query("(")).unwrap_err();
        assert_eq!(error.message, "unclosed group");
        assert!(error.to_string().contains("unclosed group"));
        let words = FindQuery {
            whole_word: true,
            ..regex_query("a1|b22")
        };
        assert_eq!(found(&e, &words), vec![0..2, 3..6]);
    }

    #[test]
    fn find_all_anchors_match_at_every_line() {
        let e = editor("ab\ncd\nab|");
        assert_eq!(found(&e, &regex_query("^ab$")), vec![0..2, 6..8]);
    }

    #[test]
    fn find_all_multiline_literal_and_crlf_text() {
        let e = Editor::new(Buffer::new("one\r\ntwo\r\nthree"));
        assert_eq!(e.buffer().rope().to_string(), "one\ntwo\nthree");
        assert_eq!(found(&e, &query("one\ntwo")), vec![0..7]);
        assert_eq!(found(&e, &query("one\r\ntwo")), vec![0..7]);
        assert_eq!(found(&e, &regex_query(r"two\nthree")), vec![4..13]);
    }

    #[test]
    fn find_all_unicode_offsets_are_bytes() {
        let e = editor("é😀 é😀|");
        assert_eq!(found(&e, &query("😀")), vec![2..6, 9..13]);
        let insensitive = FindQuery {
            case_sensitive: false,
            ..query("É")
        };
        assert_eq!(found(&e, &insensitive), vec![0..2, 7..9]);
        assert_eq!(found(&e, &regex_query(r"\p{Emoji_Presentation}")).len(), 2);
    }

    #[test]
    fn find_all_skips_empty_matches_and_caps_results() {
        let e = editor("abc|");
        assert_eq!(found(&e, &regex_query("b*")), vec![1..2]);
        let e = Editor::new(Buffer::new(&"a".repeat(150_000)));
        assert_eq!(found(&e, &query("a")).len(), 100_000);
    }

    #[test]
    fn find_next_wraps_in_both_directions() {
        let e = editor("ab ab ab|");
        let q = query("ab");
        assert_eq!(e.find_next(&q, 0, false), Some(0..2));
        assert_eq!(e.find_next(&q, 1, false), Some(3..5));
        assert_eq!(e.find_next(&q, 3, false), Some(3..5));
        assert_eq!(e.find_next(&q, 6, false), Some(6..8));
        assert_eq!(e.find_next(&q, 7, false), Some(0..2), "wraps forward");
        assert_eq!(e.find_next(&q, 8, true), Some(6..8));
        assert_eq!(e.find_next(&q, 6, true), Some(3..5));
        assert_eq!(e.find_next(&q, 3, true), Some(0..2));
        assert_eq!(e.find_next(&q, 1, true), Some(6..8), "wraps backward");
        assert_eq!(e.find_next(&q, 0, true), Some(6..8));
        assert_eq!(e.find_next(&query("zz"), 0, false), None);
        assert_eq!(e.find_next(&regex_query("("), 0, false), None);
    }

    #[test]
    fn select_match_replaces_selections() {
        assert_eq!(run("|a|b|c", |e| e.select_match(1..2)), "a{b}c");
        assert_eq!(run("é|", |e| e.select_match(1..100)), "{é}");
    }

    #[test]
    fn replace_one_match() {
        let mut e = editor("foo bar foo|");
        assert!(e.replace(&query("foo"), 8..11, "baz"));
        assert_eq!(render(&e), "foo bar baz|");
        assert!(!e.replace(&query("foo"), 4..7, "x"), "no longer a match");
        assert!(!e.replace(&query("foo"), 0..2, "x"), "not the whole match");
        assert!(!e.replace(&query("foo"), 0..99, "x"));
        assert!(!e.replace(&query(""), 0..0, "x"));
        assert!(!e.replace(&regex_query("("), 0..3, "x"));
        assert_eq!(render(&e), "foo bar baz|");
        e.undo();
        assert_eq!(render(&e), "foo bar foo|");
    }

    #[test]
    fn replace_keeps_cursors_on_their_text() {
        let mut e = editor("|ab {ab} ab|");
        assert!(e.replace(&query("ab"), 3..5, "wxyz"));
        assert_eq!(render(&e), "|ab {wxyz} ab|");
        let mut e = editor("ab| ab");
        assert!(e.replace(&query("ab"), 0..2, ""));
        assert_eq!(render(&e), "| ab");
    }

    #[test]
    fn replace_expands_regex_groups() {
        let mut e = editor("john smith|");
        assert!(e.replace(&regex_query(r"(\w+) (\w+)"), 0..10, "$2, $1"));
        assert_eq!(e.buffer().rope().to_string(), "smith, john");

        let mut e = editor("key=value|");
        let named = regex_query(r"(?P<k>\w+)=(?P<v>\w+)");
        assert!(e.replace(&named, 0..9, "${v}=${k} $$ \\t."));
        assert_eq!(e.buffer().rope().to_string(), "value=key $ \t.");

        let mut e = editor("a.b|");
        assert!(e.replace(&query("a.b"), 0..3, "$1\\n"));
        assert_eq!(
            e.buffer().rope().to_string(),
            "$1\\n",
            "literal stays literal"
        );
    }

    #[test]
    fn replace_sees_the_context_of_a_match() {
        let mut e = editor("cat concat|");
        let words = FindQuery {
            whole_word: true,
            ..query("cat")
        };
        assert!(!e.replace(&words, 7..10, "dog"));
        assert!(e.replace(&words, 0..3, "dog"));
        assert_eq!(e.buffer().rope().to_string(), "dog concat");
    }

    #[test]
    fn replace_all_is_one_undo_step() {
        let mut e = editor("ab |x ab y| ab");
        assert_eq!(e.replace_all(&query("ab"), "xyz"), 3);
        assert_eq!(render(&e), "xyz |x xyz y| xyz");
        e.undo();
        assert_eq!(render(&e), "ab |x ab y| ab");
        assert!(!e.buffer().can_undo());
        e.redo();
        assert_eq!(e.buffer().rope().to_string(), "xyz x xyz y xyz");
    }

    #[test]
    fn replace_all_selection_covering_a_match_covers_the_replacement() {
        assert_eq!(
            run("{ab} ab", |e| {
                e.replace_all(&query("ab"), "xyz");
            }),
            "{xyz} xyz"
        );
    }

    #[test]
    fn replace_all_with_groups_unicode_and_no_matches() {
        let mut e = editor("é1 é22|");
        assert_eq!(e.replace_all(&regex_query(r"é(\d+)"), "<$1>"), 2);
        assert_eq!(render(&e), "<1> <22>|");
        assert_eq!(e.replace_all(&query("zzz"), "x"), 0);
        assert_eq!(e.replace_all(&regex_query("("), "x"), 0);
        assert_eq!(e.replace_all(&query(""), "x"), 0);
        e.undo();
        assert_eq!(render(&e), "é1 é22|");
        assert!(
            !e.buffer().can_undo(),
            "only the real replacement was recorded"
        );
    }

    #[test]
    fn replace_all_spans_lines_and_inserts_breaks() {
        let mut e = editor("a, b, c|");
        assert_eq!(e.replace_all(&query(", "), "\n"), 2);
        assert_eq!(e.buffer().rope().to_string(), "a\nb\nc");
        let mut e = editor("a, b|");
        assert_eq!(e.replace_all(&regex_query(", "), "\\n"), 1);
        assert_eq!(e.buffer().rope().to_string(), "a\nb");
        let mut e = editor("a\nb\nc|");
        assert_eq!(e.replace_all(&query("a\nb"), "X"), 1);
        assert_eq!(render(&e), "X\nc|");
    }

    #[test]
    fn replace_all_handles_touching_matches() {
        assert_eq!(
            run("aaaa|", |e| {
                e.replace_all(&query("aa"), "b");
            }),
            "bb|"
        );
    }

    // Auto-closing pairs

    #[test]
    fn opening_bracket_pairs_before_blank_or_closer() {
        assert_eq!(typed("|", "("), "(|)");
        assert_eq!(typed("|", "["), "[|]");
        assert_eq!(typed("|", "{"), "«|»");
        assert_eq!(typed("a |  b", "("), "a (|)  b");
        assert_eq!(typed("a|\nb", "("), "a(|)\nb");
        assert_eq!(typed("(|)", "["), "([|])");
        assert_eq!(typed("(|)", "("), "((|))");
        assert_eq!(typed("|,", "("), "(|),");
        assert_eq!(typed("|;", "["), "[|];");
        assert_eq!(typed("|:", "{"), "«|»:");
        assert_eq!(typed("|\"", "("), "(|)\"");
        assert_eq!(typed("f|", "("), "f(|)");
    }

    #[test]
    fn opening_bracket_stays_single_before_word_characters() {
        assert_eq!(typed("|foo", "("), "(|foo");
        assert_eq!(typed("|é", "["), "[|é");
        assert_eq!(typed("|_x", "{"), "«|_x");
        assert_eq!(typed("|.", "("), "(|.");
    }

    #[test]
    fn closing_bracket_steps_over_the_same_one() {
        assert_eq!(typed("|", "()"), "()|");
        assert_eq!(typed("|", "(a)"), "(a)|");
        assert_eq!(typed("|", "{[()]}"), "«[()]»|");
        assert_eq!(typed("a|)", ")"), "a)|");
        assert_eq!(typed("|]", ")"), ")|]");
        assert_eq!(typed("a|b", ")"), "a)|b");
    }

    #[test]
    fn quotes_pair_unless_the_previous_character_is_a_word() {
        assert_eq!(typed("|", "\""), "\"|\"");
        assert_eq!(typed("|", "'"), "'|'");
        assert_eq!(typed("|", "`"), "`|`");
        assert_eq!(typed("x = |", "\""), "x = \"|\"");
        assert_eq!(typed("f(|)", "\""), "f(\"|\")");
        assert_eq!(typed("don|", "'"), "don'|");
        assert_eq!(typed("|", "don't"), "don't|");
        assert_eq!(typed("é|", "'"), "é'|");
        assert_eq!(typed("1|", "\""), "1\"|");
        assert_eq!(typed("|foo", "\""), "\"|foo");
    }

    #[test]
    fn quotes_step_over_and_skip_lifetimes_and_triples() {
        assert_eq!(typed("|", "\"\""), "\"\"|");
        assert_eq!(typed("|", "\"abc\""), "\"abc\"|");
        assert_eq!(typed("|", "''"), "''|");
        assert_eq!(typed("&|", "'"), "&'|");
        assert_eq!(typed("|", "\"\"\""), "\"\"\"|");
        assert_eq!(typed("|", "```"), "```|");
        let mut e = Editor::new(Buffer::new("Foo<"));
        e.set_cursor(4, false);
        e.type_text("'");
        assert_eq!(e.buffer().rope().to_string(), "Foo<'");
    }

    #[test]
    fn typing_wraps_selections() {
        assert_eq!(typed("a{bc}d", "("), "a({bc})d");
        assert_eq!(typed("a{bc}d", "\""), "a\"{bc}\"d");
        assert_eq!(typed("a{bc}d", "'"), "a'{bc}'d");
        assert_eq!(typed("a<bc>d", "["), "a[<bc>]d");
        assert_eq!(typed("{a\nb}", "{"), "«{a\nb}»");
        assert_eq!(typed("a{é😀}d", "`"), "a`{é😀}`d");
        assert_eq!(typed("a{bc}d", "(["), "a([{bc}])d", "wrapping nests");
        assert_eq!(typed("a{bc}d", ")"), "a)|d", "closers replace");
        assert_eq!(typed("a{bc}d", "x"), "ax|d");
    }

    #[test]
    fn typing_pairs_with_multiple_cursors() {
        assert_eq!(typed("|\n|", "("), "(|)\n(|)");
        assert_eq!(typed("|a\n|", "("), "(|a\n(|)");
        assert_eq!(typed("(|)\n|", ")"), "()|\n)|");
        assert_eq!(typed("{a} {b}", "("), "({a}) ({b})");
    }

    fn with_typing(marked: &str, typing: Typing) -> Editor {
        let mut e = editor(marked);
        e.settings_mut().typing = typing;
        e
    }

    #[test]
    fn a_language_chooses_what_pairs_up() {
        let typing = Typing {
            brackets: vec![('[', ']')],
            quotes: vec!['$'],
            indent_after: vec!['='],
            ..Typing::default()
        };
        let text = |e: &Editor| e.buffer().rope().to_string();

        let mut e = with_typing("|", typing.clone());
        e.type_text("[");
        assert_eq!(text(&e), "[]");
        e.type_text("$");
        assert_eq!(text(&e), "[$$]");
        // What the language does not pair is typed as it is.
        let mut e = with_typing("|", typing.clone());
        e.type_text("(");
        e.type_text("\"");
        assert_eq!(text(&e), "(\"");

        let mut e = with_typing("[|]", typing.clone());
        e.backspace();
        assert_eq!(text(&e), "");

        let mut e = with_typing("a =|", typing.clone());
        e.newline();
        assert_eq!(text(&e), "a =\n    ");
        let mut e = with_typing("a (|", typing);
        e.newline();
        assert_eq!(text(&e), "a (\n");
    }

    #[test]
    fn a_language_adds_characters_to_words() {
        let dashed = || Typing {
            word_chars: vec!['-'],
            ..Typing::default()
        };
        let mut e = with_typing("a re|quests-per-minute b", dashed());
        e.select_word_at(5);
        assert_eq!(e.selections().newest().range(), 2..21);
        // The default stops at the dash.
        let mut plain = editor("a re|quests-per-minute b");
        plain.select_word_at(5);
        assert_eq!(plain.selections().newest().range(), 2..10);

        let mut e = with_typing("|requests-per-minute b", dashed());
        e.move_cursors(Motion::WordRight, false);
        assert_eq!(e.selections().newest().head, 19);
        e.move_cursors(Motion::WordLeft, false);
        assert_eq!(e.selections().newest().head, 0);

        let mut e = with_typing("requests-per-minute|", dashed());
        e.delete_word_left();
        assert_eq!(e.buffer().rope().to_string(), "");
    }

    #[test]
    fn a_given_column_indents_the_new_line() {
        let text = |e: &Editor| e.buffer().rope().to_string();
        let mut e = editor("do|");
        e.newline_with(|_| Some(6));
        assert_eq!(text(&e), "do\n      ");
        assert_eq!(e.selections().newest().head, 9);
        // Tab indentation fills the columns with tabs, as for any new line.
        let mut e = editor("do|");
        e.settings_mut().insert_spaces = false;
        e.newline_with(|_| Some(8));
        assert_eq!(text(&e), "do\n\t\t");
        // The offset the line breaks at is the one after the blanks that are trimmed.
        let mut e = editor("do   |");
        e.newline_with(|offset| {
            assert_eq!(offset, 2);
            None
        });
        assert_eq!(text(&e), "do\n");
        // A bracket pair around the cursor keeps its three lines.
        let mut e = editor("a «|»");
        e.newline_with(|_| Some(20));
        assert_eq!(text(&e), "a {\n    \n}");
    }

    #[test]
    fn brackets_match_by_the_languages_pairs() {
        let typing = Typing {
            brackets: vec![('[', ']')],
            ..Typing::default()
        };
        let e = with_typing("[a (b) ]", typing);
        assert_eq!(e.matching_bracket(1), Some((0, 7)));
        assert_eq!(e.matching_bracket(4), None);
        assert_eq!(editor("(a)").matching_bracket(1), Some((0, 2)));
    }

    #[test]
    fn typing_pairs_follow_the_newest_cursor() {
        let mut e = editor("|\n|");
        e.type_text("(");
        assert_eq!(e.buffer().rope().to_string(), "()\n()");
        assert_eq!(e.selections().newest().head, 4);
    }

    #[test]
    fn typing_multi_character_text_is_plain() {
        assert_eq!(run("|", |e| e.type_text("")), "|");
        assert_eq!(run("|", |e| e.type_text("()")), "()|");
        assert_eq!(run("|", |e| e.type_text("(a")), "(a|");
        assert_eq!(run("a{bc}d", |e| e.type_text("(x")), "a(x|d");
        assert_eq!(run("|", |e| e.type_text("a\r\nb")), "a\nb|");
    }

    #[test]
    fn auto_close_can_be_disabled() {
        let mut e = editor("|");
        e.settings_mut().auto_close = false;
        e.type_text("(");
        e.type_text(")");
        e.type_text("\"");
        assert_eq!(render(&e), "()\"|");
        let mut e = editor("a{b}c");
        e.settings_mut().auto_close = false;
        e.type_text("(");
        assert_eq!(render(&e), "a(|c");
        let mut e = editor("(|)");
        e.settings_mut().auto_close = false;
        e.backspace();
        assert_eq!(render(&e), "|)");
    }

    #[test]
    fn pair_insertion_joins_the_typing_undo_group() {
        let mut e = editor("|");
        for c in ["f", "(", "x", ")"] {
            e.type_text(c);
        }
        assert_eq!(render(&e), "f(x)|");
        e.undo();
        assert_eq!(render(&e), "|");
        assert!(!e.buffer().can_undo());
        e.redo();
        assert_eq!(e.buffer().rope().to_string(), "f(x)");
    }

    #[test]
    fn wrap_undoes_to_the_original_selection() {
        let mut e = editor("a{bc}d");
        e.type_text("(");
        e.undo();
        assert_eq!(render(&e), "a{bc}d");
    }

    #[test]
    fn backspace_removes_an_empty_pair() {
        assert_eq!(run("(|)", |e| e.backspace()), "|");
        assert_eq!(run("a[|]b", |e| e.backspace()), "a|b");
        assert_eq!(run("«|»", |e| e.backspace()), "|");
        assert_eq!(run("\"|\"", |e| e.backspace()), "|");
        assert_eq!(run("'|'", |e| e.backspace()), "|");
        assert_eq!(run("`|`", |e| e.backspace()), "|");
        assert_eq!(run("é(|)😀", |e| e.backspace()), "é|😀");
        assert_eq!(run("(|)\n[|]", |e| e.backspace()), "|\n|");
        assert_eq!(run("(a|)", |e| e.backspace()), "(|)");
        assert_eq!(run("(|]", |e| e.backspace()), "|]");
        assert_eq!(run("|()", |e| e.backspace()), "|()");
        assert_eq!(run("\"a|\"", |e| e.backspace()), "\"|\"");
    }

    #[test]
    fn backspace_pair_undoes_with_the_typing() {
        let mut e = editor("|");
        e.type_text("(");
        e.backspace();
        assert_eq!(render(&e), "|");
        e.undo();
        assert_eq!(render(&e), "|");
        assert!(!e.buffer().can_undo());
    }

    // Smart newline

    #[test]
    fn newline_indents_after_an_opener_or_colon() {
        assert_eq!(run("fn f() «|", |e| e.newline()), "fn f() «\n    |");
        assert_eq!(run("  f(|", |e| e.newline()), "  f(\n      |");
        assert_eq!(run("[|", |e| e.newline()), "[\n    |");
        assert_eq!(run("if x:|", |e| e.newline()), "if x:\n    |");
        assert_eq!(run("  if x:|", |e| e.newline()), "  if x:\n      |");
        assert_eq!(run("«  |", |e| e.newline()), "«\n    |");
        assert_eq!(run("«\t|", |e| e.newline()), "«\n    |");
        assert_eq!(run("«|x", |e| e.newline()), "«\n    |x");
        assert_eq!(run("a)|", |e| e.newline()), "a)\n|");
        assert_eq!(run("a;|", |e| e.newline()), "a;\n|");
    }

    #[test]
    fn newline_between_brackets_opens_a_block() {
        assert_eq!(run("«|»", |e| e.newline()), "«\n    |\n»");
        assert_eq!(run("(|)", |e| e.newline()), "(\n    |\n)");
        assert_eq!(run("[|]", |e| e.newline()), "[\n    |\n]");
        assert_eq!(run("  «|»", |e| e.newline()), "  «\n      |\n  »");
        assert_eq!(run("  « | »", |e| e.newline()), "  «\n      |\n  »");
        assert_eq!(run("«|»;", |e| e.newline()), "«\n    |\n»;");
        assert_eq!(run("«|)", |e| e.newline()), "«\n    |)");
        assert_eq!(run("«|]x", |e| e.newline()), "«\n    |]x");
        assert_eq!(run("é«|»😀", |e| e.newline()), "é«\n    |\n»😀");
        assert_eq!(run("««|»»", |e| e.newline()), "««\n    |\n»»");
    }

    #[test]
    fn newline_block_follows_tab_settings() {
        let mut e = editor("\tf «|»");
        e.settings_mut().insert_spaces = false;
        e.newline();
        assert_eq!(render(&e), "\tf «\n\t\t|\n\t»");
        let mut e = editor("if x:|");
        e.settings_mut().insert_spaces = false;
        e.newline();
        assert_eq!(render(&e), "if x:\n\t|");
        let mut e = editor("«|»");
        e.settings_mut().tab_width = 2;
        e.newline();
        assert_eq!(render(&e), "«\n  |\n»");
    }

    #[test]
    fn newline_block_undoes_in_one_step() {
        let mut e = editor("«|»");
        e.newline();
        e.undo();
        assert_eq!(render(&e), "«|»");
        assert!(!e.buffer().can_undo());
    }

    #[test]
    fn newline_block_with_multiple_cursors() {
        assert_eq!(
            run("«|»\nif x:|", |e| e.newline()),
            "«\n    |\n»\nif x:\n    |"
        );
        let mut e = editor("«|»\n[|]");
        e.newline();
        assert_eq!(e.selections().len(), 2);
        assert_eq!(e.buffer().rope().to_string(), "{\n    \n}\n[\n    \n]");
        assert_eq!(e.selections().newest().head, 15);
    }

    #[test]
    fn newline_with_a_selection_replaces_it() {
        assert_eq!(run("({x})", |e| e.newline()), "(\n    |\n)");
        assert_eq!(run("a({x}b", |e| e.newline()), "a(\n    |b");
    }

    // Bracket matching

    fn bracket(text: &str, offset: usize) -> Option<(usize, usize)> {
        editor(text).matching_bracket(offset)
    }

    #[test]
    fn matching_bracket_finds_the_partner() {
        assert_eq!(bracket("(a)", 0), Some((0, 2)));
        assert_eq!(bracket("(a)", 1), Some((0, 2)), "bracket before");
        assert_eq!(bracket("(a)", 2), Some((2, 0)), "bracket after");
        assert_eq!(bracket("(a)", 3), Some((2, 0)));
        assert_eq!(bracket("(a)", 99), Some((2, 0)));
        assert_eq!(bracket("a", 0), None);
        assert_eq!(bracket("", 0), None);
    }

    #[test]
    fn matching_bracket_counts_depth_per_kind() {
        assert_eq!(bracket("f(a(b)c)", 1), Some((1, 7)));
        assert_eq!(bracket("f(a(b)c)", 3), Some((3, 5)));
        assert_eq!(bracket("«[(x)]»", 0), Some((0, 6)));
        assert_eq!(bracket("«[(x)]»", 2), Some((1, 5)));
        assert_eq!(bracket("(]]", 0), None);
        assert_eq!(bracket("(a", 0), None);
        assert_eq!(bracket("a)", 2), None);
        assert_eq!(bracket("(a]b)", 0), Some((0, 4)), "other kinds are ignored");
        assert_eq!(bracket("«\n«\n»\n»", 7), Some((6, 0)));
    }

    #[test]
    fn matching_bracket_prefers_the_char_before_the_cursor() {
        assert_eq!(bracket("(a)(b)", 3), Some((2, 0)));
        assert_eq!(
            bracket("a(b)", 1),
            Some((1, 3)),
            "falls back to the char after"
        );
        assert_eq!(bracket("](x)", 1), Some((1, 3)), "an unmatched one yields");
        assert_eq!(bracket("é(😀)", 3), Some((2, 7)));
        assert_eq!(bracket("é(😀)", 7), Some((7, 2)));
        assert_eq!(bracket("é(😀)", 8), Some((7, 2)));
    }

    #[test]
    fn matching_bracket_gives_up_after_the_scan_limit() {
        let near = format!("({})", "a".repeat(99_998));
        assert_eq!(bracket(&near, 0), Some((0, near.len() - 1)));
        let far = format!("({})", "a".repeat(100_001));
        assert_eq!(bracket(&far, 0), None);
        assert_eq!(bracket(&far, far.len()), None);
    }

    #[test]
    fn jump_to_bracket_mirrors_the_cursor() {
        assert_eq!(run("(|a)", |e| e.jump_to_bracket()), "(a)|");
        assert_eq!(run("(a)|", |e| e.jump_to_bracket()), "(|a)");
        assert_eq!(run("|(a)", |e| e.jump_to_bracket()), "(a|)");
        assert_eq!(run("(a|)", |e| e.jump_to_bracket()), "|(a)");
        assert_eq!(run("a|b", |e| e.jump_to_bracket()), "a|b");
        assert_eq!(run("f(x, g(y))|", |e| e.jump_to_bracket()), "f(|x, g(y))");
        assert_eq!(run("é(|😀)", |e| e.jump_to_bracket()), "é(😀)|");
    }

    #[test]
    fn jump_to_bracket_handles_many_cursors_and_selections() {
        assert_eq!(run("(|a) [|b]", |e| e.jump_to_bracket()), "(a)| [b]|");
        assert_eq!(run("(|a) x|y", |e| e.jump_to_bracket()), "(a)| x|y");
        assert_eq!(run("(<a>)", |e| e.jump_to_bracket()), "(a)|");
        assert_eq!(run("({a})", |e| e.jump_to_bracket()), "|(a)");
    }

    #[derive(Debug, Clone)]
    enum Command {
        Insert(String),
        ReplaceRange(usize, usize, String),
        Newline,
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Tab,
        Outdent,
        Move(usize, bool),
        SetCursor(usize, bool),
        AddCursor(usize),
        SelectWordAt(usize),
        SelectLine(usize),
        SelectAll,
        AddAbove,
        AddBelow,
        SelectNext,
        Duplicate,
        DeleteLines,
        MoveUp,
        MoveDown,
        Comment,
        TypeText(String),
        JumpToBracket,
        ReplaceAll(String),
        Copy,
        Cut,
        Paste(String, bool),
        Undo,
        Redo,
    }

    const MOTIONS: [Motion; 11] = [
        Motion::Left,
        Motion::Right,
        Motion::WordLeft,
        Motion::WordRight,
        Motion::Up,
        Motion::Down,
        Motion::LineStart,
        Motion::LineEnd,
        Motion::SmartHome,
        Motion::DocumentStart,
        Motion::DocumentEnd,
    ];

    fn text_strategy() -> impl Strategy<Value = String> {
        proptest::collection::vec(
            prop_oneof![
                Just("a"),
                Just("é"),
                Just("😀"),
                Just(" "),
                Just("\t"),
                Just("\n"),
                Just("\r\n"),
                Just("foo"),
                Just("//"),
                Just("e\u{301}"),
            ],
            0..6,
        )
        .prop_map(|parts| parts.concat())
    }

    fn typed_strategy() -> impl Strategy<Value = String> {
        prop_oneof![
            Just("("),
            Just(")"),
            Just("["),
            Just("{"),
            Just("}"),
            Just("\""),
            Just("'"),
            Just("`"),
            Just("a"),
            Just("é"),
            Just("ab"),
        ]
        .prop_map(str::to_owned)
    }

    fn command_strategy() -> impl Strategy<Value = Command> {
        prop_oneof![
            text_strategy().prop_map(Command::Insert),
            (0..40usize, 0..40usize, text_strategy())
                .prop_map(|(a, b, t)| Command::ReplaceRange(a, b, t)),
            Just(Command::Newline),
            Just(Command::Backspace),
            Just(Command::Delete),
            Just(Command::DeleteWordLeft),
            Just(Command::DeleteWordRight),
            Just(Command::Tab),
            Just(Command::Outdent),
            (0..MOTIONS.len(), any::<bool>()).prop_map(|(m, x)| Command::Move(m, x)),
            (0..60usize, any::<bool>()).prop_map(|(o, x)| Command::SetCursor(o, x)),
            (0..60usize).prop_map(Command::AddCursor),
            (0..60usize).prop_map(Command::SelectWordAt),
            (0..10usize).prop_map(Command::SelectLine),
            Just(Command::SelectAll),
            Just(Command::AddAbove),
            Just(Command::AddBelow),
            Just(Command::SelectNext),
            Just(Command::Duplicate),
            Just(Command::DeleteLines),
            Just(Command::MoveUp),
            Just(Command::MoveDown),
            Just(Command::Comment),
            typed_strategy().prop_map(Command::TypeText),
            Just(Command::JumpToBracket),
            prop_oneof![Just("a"), Just("("), Just("")]
                .prop_map(|r| Command::ReplaceAll(r.to_owned())),
            Just(Command::Copy),
            Just(Command::Cut),
            (text_strategy(), any::<bool>()).prop_map(|(t, l)| Command::Paste(t, l)),
            Just(Command::Undo),
            Just(Command::Redo),
        ]
    }

    fn run_command(e: &mut Editor, command: &Command) {
        match command {
            Command::Insert(t) => e.insert(t),
            Command::ReplaceRange(a, b, t) => e.replace_range(*a..*b, t),
            Command::Newline => e.newline(),
            Command::Backspace => e.backspace(),
            Command::Delete => e.delete(),
            Command::DeleteWordLeft => e.delete_word_left(),
            Command::DeleteWordRight => e.delete_word_right(),
            Command::Tab => e.tab(),
            Command::Outdent => e.outdent(),
            Command::Move(m, x) => e.move_cursors(MOTIONS[*m], *x),
            Command::SetCursor(o, x) => e.set_cursor(*o, *x),
            Command::AddCursor(o) => e.add_cursor(*o),
            Command::SelectWordAt(o) => e.select_word_at(*o),
            Command::SelectLine(r) => e.select_line(*r),
            Command::SelectAll => e.select_all(),
            Command::AddAbove => e.add_cursor_above(),
            Command::AddBelow => e.add_cursor_below(),
            Command::SelectNext => e.select_next_occurrence(),
            Command::Duplicate => e.duplicate_lines(),
            Command::DeleteLines => e.delete_lines(),
            Command::MoveUp => e.move_lines_up(),
            Command::MoveDown => e.move_lines_down(),
            Command::Comment => e.toggle_line_comment("// "),
            Command::TypeText(t) => e.type_text(t),
            Command::JumpToBracket => e.jump_to_bracket(),
            Command::ReplaceAll(r) => {
                e.replace_all(&query("foo"), r);
            }
            Command::Copy => {
                e.copy();
            }
            Command::Cut => {
                e.cut();
            }
            Command::Paste(text, line_mode) => e.paste(&ClipboardText {
                text: text.clone(),
                line_mode: *line_mode,
                first_line_indent: None,
            }),
            Command::Undo => e.undo(),
            Command::Redo => e.redo(),
        }
    }

    fn assert_valid(e: &Editor) {
        let text = e.buffer().rope().to_string();
        assert!(!text.contains('\r'));
        let mut previous_end = None;
        for s in e.selections() {
            for offset in [s.anchor, s.head] {
                assert!(offset <= text.len(), "{s:?} beyond {}", text.len());
                assert!(text.is_char_boundary(offset), "{s:?} in {text:?}");
            }
            if let Some(end) = previous_end {
                assert!(end < s.range().start);
            }
            previous_end = Some(s.range().end);
        }
        assert!(e.selections().newest_index() < e.selections().len());
    }

    /// An editor over the start of a file of numbered lines, which is still being read, and the
    /// whole file as it is read at last.
    fn start_of_a_file() -> (tempfile::TempDir, Editor, Buffer) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("numbered.txt");
        let mut text = String::new();
        for n in 0..500 {
            writeln!(text, "line {n}").unwrap();
        }
        std::fs::write(&path, text).unwrap();
        let start = Buffer::open_start(&path, 200).unwrap();
        (dir, Editor::new(start), Buffer::open(&path).unwrap())
    }

    #[test]
    fn a_refused_edit_is_noted_once_and_leaves_the_cursor_and_the_text() {
        let (_dir, mut editor, _) = start_of_a_file();
        editor.set_cursor(3, false);
        let before = editor.buffer().rope().to_string();
        assert!(!editor.take_refused());
        editor.insert("x");
        editor.delete_lines();
        assert!(editor.take_refused());
        assert!(!editor.take_refused(), "asking clears it");
        assert_eq!(editor.buffer().rope().to_string(), before);
        assert_eq!(editor.selections().newest().head, 3);
        // Moving and selecting are not edits.
        editor.move_cursors(Motion::Right, true);
        editor.select_all();
        assert!(!editor.take_refused());
    }

    #[test]
    fn the_cursor_stays_where_it_was_when_the_whole_file_takes_the_place_of_its_start() {
        let (_dir, mut editor, whole) = start_of_a_file();
        editor.set_cursor(40, false);
        assert!(editor.finish_loading(whole));
        assert_eq!(editor.selections().newest().head, 40);
        editor.insert("x");
        assert!(!editor.take_refused());
        assert!(editor.is_dirty());
    }

    proptest! {
        #[test]
        fn random_commands_keep_selections_valid(
            initial in text_strategy(),
            commands in proptest::collection::vec(command_strategy(), 1..40),
        ) {
            let mut e = Editor::new(Buffer::new(&initial));
            for command in &commands {
                run_command(&mut e, command);
                assert_valid(&e);
            }
        }

        #[test]
        fn undoing_everything_restores_the_original_text(
            initial in text_strategy(),
            commands in proptest::collection::vec(command_strategy(), 1..30),
        ) {
            let mut e = Editor::new(Buffer::new(&initial));
            let original = e.buffer().rope().to_string();
            for command in &commands {
                if !matches!(command, Command::Undo | Command::Redo) {
                    run_command(&mut e, command);
                }
            }
            while e.buffer().can_undo() {
                e.undo();
                assert_valid(&e);
            }
            prop_assert_eq!(e.buffer().rope().to_string(), original);
        }
    }
}
