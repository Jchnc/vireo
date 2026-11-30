//! Inlay hints: text shown inside the code that is not part of the buffer,
//! such as inferred types and parameter names.
//!
//! Hints are anchored at byte offsets of the text they were computed for and
//! moved along as the text changes. [`LineHint`]s are what one line needs to
//! shape and wrap itself.

use std::ops::Range;
use std::sync::Arc;

use ropey::Rope;
use unicode_width::UnicodeWidthStr;
use vireo_editor_core::Buffer;
use vireo_ui::gpui::{Hsla, SharedString};

use crate::edit_map::{Run, Span};
use crate::geometry::MAX_SHAPED_BYTES;

/// Longest label shown, in characters; longer ones end in an ellipsis.
const MAX_LABEL_CHARS: usize = 60;

/// Longest label kept, in characters, for the tooltip of a shortened one.
const MAX_FULL_CHARS: usize = 600;

/// What an [`InlayHint`] tells about, which decides where the caret sits
/// beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlayKind {
    /// The type of the code before it.
    Type,
    /// The name of the parameter the argument after it is passed to.
    Parameter,
    /// Anything else, such as the item a closing brace ends.
    Other,
}

/// Text shown at a position of the document without being part of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHint {
    /// Byte offset in the text of the version the hints were set for.
    pub offset: usize,
    /// The text of the hint.
    pub label: String,
    /// What the hint is about.
    pub kind: InlayKind,
    /// A space separates the hint from the text before it.
    pub padding_left: bool,
    /// A space separates the hint from the text after it.
    pub padding_right: bool,
}

/// How a chip is told from others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipTone {
    /// A place that is there.
    #[default]
    Normal,
    /// A place that is gone: struck through and in the color of an error.
    Missing,
    /// A place that is not at hand, such as one in a folder that is not open.
    Dimmed,
}

/// What a chip is drawn with, apart from its words.
#[derive(Clone, Debug, PartialEq)]
pub struct ChipLook {
    /// The path of the icon drawn at the start of the chip.
    pub icon: SharedString,
    /// The color of the icon.
    pub tint: Hsla,
    /// What the chip is, for its color.
    pub tone: ChipTone,
    /// What shows when the pointer rests on the chip.
    pub tip: SharedString,
}

/// A stretch of the text drawn as one small label with an icon, such as a reference to a file,
/// in place of the words it is written as. The text keeps the words, so that saving, copying
/// and searching see them; the chip is how they are shown, and the cursor passes over it as
/// one character.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    /// Byte offset of the first of the words the chip stands for, in the text of the version it
    /// was made for.
    pub offset: usize,
    /// How many bytes of text it stands for.
    pub len: usize,
    /// What it says.
    pub label: String,
    /// How it is drawn.
    pub look: ChipLook,
}

/// How many columns the icon of a chip takes in front of its label.
pub(crate) const CHIP_ICON_COLUMNS: usize = 2;

/// A hint as one line sees it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LineHint {
    /// Byte column of the source line the hint is anchored at.
    pub column: usize,
    /// What is inserted in the line: the label with its padding.
    pub text: String,
    /// Byte range of `text` that the background is drawn behind.
    pub pill: Range<usize>,
    /// Display columns of `text`.
    pub width: usize,
    /// The whole label, when `text` shows it shortened.
    pub full: Option<SharedString>,
    /// The hint follows the text before its anchor; otherwise it leads the
    /// text after it.
    pub trailing: bool,
    /// How many bytes of the source line after `column` the hint stands for and hides, which
    /// is none for a hint and the words of a chip for a chip.
    pub replaces: usize,
    /// How a chip is drawn; none for a hint.
    pub look: Option<ChipLook>,
    /// Whether it is the suggestion shown after the cursor, which has no background.
    pub ghost: bool,
}

/// The longest suggestion shown, in characters of its first line.
const MAX_GHOST_CHARS: usize = 120;

/// A suggestion of text to write at the cursor, shown faint after it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Ghost {
    /// Byte offset of the cursor, in the text of the version the hints are at.
    offset: usize,
    /// What would be written.
    text: String,
}

impl LineHint {
    /// The suggestion `text` shown after the cursor, at byte `column` of its line: its first
    /// line, and how many more there are. The rows below are the text's own, so the rest of
    /// the suggestion is not drawn there; Tab writes all of it.
    fn of_ghost(text: &str, column: usize) -> Self {
        let first = text.lines().next().unwrap_or_default();
        let mut shown: String = first.chars().take(MAX_GHOST_CHARS).collect();
        if first.chars().count() > MAX_GHOST_CHARS {
            shown.push('\u{2026}');
        }
        let more = text.trim_end().lines().count().saturating_sub(1);
        if more > 0 {
            let lines = if more == 1 { "line" } else { "lines" };
            shown = format!("{shown} \u{2026} +{more} {lines}");
        }
        Self {
            column,
            width: shown.width(),
            pill: 0..0,
            text: shown,
            full: None,
            trailing: true,
            replaces: 0,
            look: None,
            ghost: true,
        }
    }

    /// The chip `chip` as it is placed in a line, at byte `column` of it.
    fn of_chip(chip: &Chip, column: usize) -> Self {
        let mut text = " ".repeat(CHIP_ICON_COLUMNS);
        text.push_str(&chip.label);
        text.push(' ');
        Self {
            column,
            width: text.width(),
            pill: 0..text.len(),
            text,
            full: Some(chip.look.tip.clone()),
            trailing: true,
            replaces: chip.len,
            look: Some(chip.look.clone()),
            ghost: false,
        }
    }

    fn new(hint: &InlayHint, column: usize) -> Self {
        let left = usize::from(hint.padding_left);
        let shown = shorten(&hint.label);
        let full =
            (shown.len() != hint.label.len()).then(|| SharedString::from(hint.label.clone()));
        let mut text = String::with_capacity(shown.len() + 2);
        if hint.padding_left {
            text.push(' ');
        }
        text.push_str(&shown);
        let pill = left..text.len();
        if hint.padding_right {
            text.push(' ');
        }
        Self {
            column,
            width: text.width(),
            text,
            pill,
            full,
            trailing: hint.kind != InlayKind::Parameter,
            replaces: 0,
            look: None,
            ghost: false,
        }
    }
}

/// The hints of one view, kept in step with the text.
#[derive(Clone, Default)]
pub(crate) struct Inlays {
    /// Sorted by offset, at the text of buffer `version`.
    hints: Arc<[InlayHint]>,
    /// Sorted by offset, at the text of the same version.
    chips: Arc<[Chip]>,
    version: u64,
    /// Changes whenever the hints change other than by following edits, so
    /// caches of shaped lines and wrapped rows can tell.
    generation: u64,
    /// The suggestion shown after the cursor. Any edit takes it away: it is for the text as it
    /// was.
    ghost: Option<Ghost>,
}

impl Inlays {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Replaces the hints, given for buffer `version`. Returns whether
    /// anything changed.
    pub(crate) fn set(&mut self, buffer: &Buffer, version: u64, mut hints: Vec<InlayHint>) -> bool {
        for hint in &mut hints {
            hint.label = tidy_label(&hint.label);
        }
        hints.retain(|hint| !hint.label.is_empty());
        hints.sort_by_key(|hint| hint.offset);
        self.sync(buffer);
        let moved = Self {
            hints: hints.into(),
            chips: Arc::clone(&self.chips),
            version,
            generation: self.generation,
            ghost: self.ghost.clone(),
        }
        .synced(buffer);
        if moved.hints == self.hints {
            return false;
        }
        *self = Self {
            generation: self.generation + 1,
            ..moved
        };
        true
    }

    /// Replaces the chips, given for buffer `version`. Returns whether anything changed.
    pub(crate) fn set_chips(
        &mut self,
        buffer: &Buffer,
        version: u64,
        mut chips: Vec<Chip>,
    ) -> bool {
        chips.retain(|chip| chip.len > 0);
        chips.sort_by_key(|chip| chip.offset);
        self.sync(buffer);
        let moved = Self {
            hints: Arc::clone(&self.hints),
            chips: chips.into(),
            version,
            generation: self.generation,
            ghost: self.ghost.clone(),
        }
        .synced(buffer);
        if moved.chips == self.chips {
            return false;
        }
        *self = Self {
            generation: self.generation + 1,
            ..moved
        };
        true
    }

    /// The chips, at the text of the buffer the hints were last synced with.
    pub(crate) fn chips(&self) -> &[Chip] {
        &self.chips
    }

    /// Moves the hints along the edits made since they were set. Hints in
    /// replaced text are dropped.
    pub(crate) fn sync(&mut self, buffer: &Buffer) {
        if self.version != buffer.version() {
            *self = std::mem::take(self).synced(buffer);
        }
    }

    fn synced(self, buffer: &Buffer) -> Self {
        if self.version == buffer.version() {
            return self;
        }
        let changes = buffer.changes_since(self.version);
        let runs = changes
            .as_deref()
            .map(|changes| Run::split(changes, Span::bytes));
        let hints = match (&runs, self.hints.is_empty()) {
            (_, true) => self.hints,
            (Some(runs), false) => self
                .hints
                .iter()
                .filter_map(|hint| {
                    Some(InlayHint {
                        offset: map_offset(hint.offset, runs)?,
                        ..hint.clone()
                    })
                })
                .collect(),
            // The history is gone, so nothing says where they went.
            (None, false) => Arc::default(),
        };
        let chips = match (&runs, self.chips.is_empty()) {
            (_, true) => self.chips,
            (Some(runs), false) => self
                .chips
                .iter()
                .filter_map(|chip| {
                    let start = map_offset(chip.offset, runs)?;
                    // Its last byte, so that what is typed right after it is not part of it.
                    let end = map_offset(chip.offset + chip.len - 1, runs)? + 1;
                    // Text typed inside it makes it something else.
                    (end - start == chip.len).then(|| Chip {
                        offset: start,
                        ..chip.clone()
                    })
                })
                .collect(),
            (None, false) => Arc::default(),
        };
        Self {
            hints,
            chips,
            version: buffer.version(),
            generation: self.generation,
            ghost: None,
        }
    }

    /// Shows `text` faint after the cursor at byte `offset` of the buffer as it is now, or takes
    /// the suggestion away. Returns whether anything changed.
    pub(crate) fn set_ghost(
        &mut self,
        buffer: &Buffer,
        offset: usize,
        text: Option<String>,
    ) -> bool {
        self.sync(buffer);
        let ghost = text
            .filter(|text| !text.trim().is_empty())
            .map(|text| Ghost { offset, text });
        if ghost == self.ghost {
            return false;
        }
        self.ghost = ghost;
        self.generation += 1;
        true
    }

    /// The suggestion and where it goes, when there is one.
    pub(crate) fn ghost(&self) -> Option<(usize, &str)> {
        self.ghost
            .as_ref()
            .map(|ghost| (ghost.offset, ghost.text.as_str()))
    }

    /// The hints anchored in line `row` of `rope`, in the order they are
    /// shown: by column, those that follow the text before them first.
    pub(crate) fn line(&self, rope: &Rope, row: usize) -> Vec<LineHint> {
        if (self.hints.is_empty() && self.chips.is_empty() && self.ghost.is_none())
            || row >= rope.len_lines()
        {
            return Vec::new();
        }
        let text = rope.line(row);
        let start = rope.line_to_byte(row);
        let len = text.len_bytes()
            - usize::from(text.len_bytes() > 0 && text.byte(text.len_bytes() - 1) == b'\n');
        // Hints in a line too long to shape in full would land at its cut.
        if len > MAX_SHAPED_BYTES {
            return Vec::new();
        }
        let first = self.hints.partition_point(|hint| hint.offset < start);
        let mut out: Vec<LineHint> = self.hints[first..]
            .iter()
            .take_while(|hint| hint.offset <= start + len)
            .map(|hint| LineHint::new(hint, hint.offset - start))
            .collect();
        let first = self.chips.partition_point(|chip| chip.offset < start);
        out.extend(
            self.chips[first..]
                .iter()
                .take_while(|chip| chip.offset < start + len)
                // A chip that does not end on its line is not drawn.
                .filter(|chip| chip.offset + chip.len <= start + len)
                .map(|chip| LineHint::of_chip(chip, chip.offset - start)),
        );
        if let Some(ghost) = self
            .ghost
            .as_ref()
            .filter(|ghost| ghost.offset >= start && ghost.offset <= start + len)
        {
            out.push(LineHint::of_ghost(&ghost.text, ghost.offset - start));
        }
        out.sort_by_key(|hint| (hint.column, !hint.trailing));
        out
    }
}

/// The label on one line, no longer than [`MAX_FULL_CHARS`].
fn tidy_label(label: &str) -> String {
    let mut out: String = label
        .chars()
        .take(MAX_FULL_CHARS + 1)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if out.chars().count() > MAX_FULL_CHARS {
        out = out.chars().take(MAX_FULL_CHARS - 1).collect();
        out.push('…');
    }
    out.trim().to_owned()
}

/// `label` as shown in the line: cut to [`MAX_LABEL_CHARS`] ending in an
/// ellipsis when longer.
fn shorten(label: &str) -> String {
    if label.chars().count() <= MAX_LABEL_CHARS {
        return label.to_owned();
    }
    let mut out: String = label.chars().take(MAX_LABEL_CHARS - 1).collect();
    out.push('…');
    out
}

/// Where a hint at `offset` is after the changes of `runs`, or `None` when
/// an edit replaced the text it sat inside.
pub(crate) fn map_offset(offset: usize, runs: &[Run<'_>]) -> Option<usize> {
    runs.iter()
        .try_fold(offset, |offset, run| map_through(run, offset))
}

/// The same as following `offset` through the changes of `run` one by one,
/// but the changes that start past it are jumped over.
fn map_through(run: &Run<'_>, offset: usize) -> Option<usize> {
    let mut at = 0;
    while at < run.len() {
        let span = run.span(at);
        if offset >= span.old_end {
            // Past this change, so past the rest: they only move it.
            return Some(run.shifted(at, offset));
        }
        let near = run.skip_above(at, offset);
        if near > at {
            at = near;
            continue;
        }
        if offset > span.start {
            return None;
        }
        at += 1;
    }
    Some(offset)
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::{Edit, Point, TextChange};

    use crate::edit_map::testing::{Rng, numbered_lines, random_edits};

    use super::*;

    fn hint(offset: usize, label: &str, kind: InlayKind) -> InlayHint {
        InlayHint {
            offset,
            label: label.to_owned(),
            kind,
            padding_left: false,
            padding_right: false,
        }
    }

    #[test]
    fn labels_are_one_line_and_bounded() {
        assert_eq!(tidy_label("a\nb\tc"), "a b c");
        assert_eq!(tidy_label("  : u8 "), ": u8");
        let long = "x".repeat(2000);
        let tidy = tidy_label(&long);
        assert_eq!(tidy.chars().count(), MAX_FULL_CHARS);
        assert!(tidy.ends_with('…'));
    }

    #[test]
    fn long_labels_are_cut_in_the_line_but_kept_for_the_tooltip() {
        let long = "x".repeat(200);
        let shown = shorten(&long);
        assert_eq!(shown.chars().count(), MAX_LABEL_CHARS);
        assert!(shown.ends_with('…'));
        let line = LineHint::new(&hint(0, &long, InlayKind::Type), 0);
        assert_eq!(line.text, shown);
        assert_eq!(line.full.as_deref(), Some(long.as_str()));
        // A label that fits needs no tooltip.
        let short = LineHint::new(&hint(0, ": u8", InlayKind::Type), 0);
        assert_eq!(short.full, None);
    }

    #[test]
    fn line_hints_carry_padding_and_width() {
        let mut parameter = hint(4, "len:", InlayKind::Parameter);
        parameter.padding_right = true;
        let line = LineHint::new(&parameter, 4);
        assert_eq!(line.text, "len: ");
        assert_eq!(line.pill, 0..4);
        assert_eq!(line.width, 5);
        assert!(!line.trailing);

        let mut ty = hint(1, ": 日", InlayKind::Type);
        ty.padding_left = true;
        let line = LineHint::new(&ty, 1);
        assert_eq!(line.text, " : 日");
        assert_eq!(line.pill, 1..line.text.len());
        assert_eq!(line.width, 5);
        assert!(line.trailing);
    }

    #[test]
    fn lines_get_their_hints_in_display_order() {
        let buffer = Buffer::new("let x = f(1);\nlet y = 2;\n");
        let mut inlays = Inlays::default();
        let hints = vec![
            hint(18, ": u8", InlayKind::Type),
            hint(10, "n:", InlayKind::Parameter),
            hint(5, ": u8", InlayKind::Type),
            hint(10, ": f", InlayKind::Other),
            hint(14, "// end", InlayKind::Other),
        ];
        assert!(inlays.set(&buffer, buffer.version(), hints));
        let first: Vec<_> = inlays
            .line(buffer.rope(), 0)
            .into_iter()
            .map(|hint| (hint.column, hint.text))
            .collect();
        assert_eq!(
            first,
            [
                (5, ": u8".to_owned()),
                (10, ": f".to_owned()),
                (10, "n:".to_owned()),
            ]
        );
        // The break itself belongs to the line it ends; the next starts after.
        let second: Vec<_> = inlays
            .line(buffer.rope(), 1)
            .into_iter()
            .map(|hint| (hint.column, hint.text))
            .collect();
        assert_eq!(second, [(0, "// end".to_owned()), (4, ": u8".to_owned())]);
        assert_eq!(inlays.line(buffer.rope(), 2), Vec::new());
    }

    #[test]
    fn a_hint_at_the_end_of_a_line_stays_on_it() {
        let buffer = Buffer::new("ab\ncd");
        let mut inlays = Inlays::default();
        inlays.set(
            &buffer,
            buffer.version(),
            vec![hint(2, ": x", InlayKind::Type)],
        );
        assert_eq!(inlays.line(buffer.rope(), 0).len(), 1);
        assert_eq!(inlays.line(buffer.rope(), 1), Vec::new());
    }

    #[test]
    fn setting_equal_hints_changes_nothing() {
        let buffer = Buffer::new("let x = 1;");
        let mut inlays = Inlays::default();
        let hints = vec![hint(5, ": i32", InlayKind::Type)];
        assert!(inlays.set(&buffer, buffer.version(), hints.clone()));
        let generation = inlays.generation();
        assert!(!inlays.set(&buffer, buffer.version(), hints));
        assert_eq!(inlays.generation(), generation);
        assert!(inlays.set(&buffer, buffer.version(), Vec::new()));
        assert_eq!(inlays.generation(), generation + 1);
    }

    #[test]
    fn hints_follow_edits_and_die_with_replaced_text() {
        let mut buffer = Buffer::new("let a = 1;\nlet b = 2;\n");
        let version = buffer.version();
        let mut inlays = Inlays::default();
        inlays.set(
            &buffer,
            version,
            vec![
                hint(5, ": a", InlayKind::Type),
                hint(16, ": b", InlayKind::Type),
            ],
        );
        // Typing before the first hint moves both.
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "// c\n".to_owned(),
            }])
            .expect("edit");
        inlays.sync(&buffer);
        let offsets: Vec<_> = inlays.hints.iter().map(|hint| hint.offset).collect();
        assert_eq!(offsets, [10, 21]);
        // Replacing text around the first hint drops it.
        buffer
            .edit(vec![Edit {
                range: 8..12,
                text: "xyz".to_owned(),
            }])
            .expect("edit");
        inlays.sync(&buffer);
        let offsets: Vec<_> = inlays.hints.iter().map(|hint| hint.offset).collect();
        assert_eq!(offsets, [20]);
    }

    #[test]
    fn hints_for_an_older_text_are_moved_when_set() {
        let mut buffer = Buffer::new("ab");
        let old = buffer.version();
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "xx".to_owned(),
            }])
            .expect("edit");
        let mut inlays = Inlays::default();
        inlays.set(&buffer, old, vec![hint(1, ": t", InlayKind::Type)]);
        assert_eq!(inlays.hints[0].offset, 3);
    }

    #[test]
    fn offsets_map_through_changes() {
        let at = Point { row: 0, column: 0 };
        let change = |start, old_end, new_end| TextChange {
            start,
            old_end,
            new_end,
            start_point: at,
            old_end_point: at,
            new_end_point: at,
        };
        let mapped =
            |offset, changes: &[TextChange]| map_offset(offset, &Run::split(changes, Span::bytes));
        assert_eq!(mapped(5, &[change(0, 0, 3)]), Some(8));
        assert_eq!(mapped(5, &[change(5, 5, 7)]), Some(7));
        assert_eq!(mapped(5, &[change(5, 9, 6)]), Some(5));
        assert_eq!(mapped(6, &[change(5, 9, 6)]), None);
        assert_eq!(mapped(9, &[change(5, 9, 6)]), Some(6));
        assert_eq!(mapped(2, &[change(5, 9, 6)]), Some(2));
    }

    /// What `map_offset` replaced: every change in turn.
    fn map_one_at_a_time(mut offset: usize, changes: &[TextChange]) -> Option<usize> {
        for change in changes {
            if offset > change.start && offset < change.old_end {
                return None;
            }
            if offset >= change.old_end {
                offset = offset - change.old_end + change.new_end;
            }
        }
        Some(offset)
    }

    #[test]
    fn offsets_follow_random_edits_as_they_did_one_change_at_a_time() {
        let mut rng = Rng::new(0x1a1a);
        for _ in 0..300 {
            let mut buffer = Buffer::new(&numbered_lines(3 + rng.below(30)));
            let version = buffer.version();
            let len = buffer.len();
            let versions = 1 + rng.below(4);
            random_edits(&mut rng, &mut buffer, versions);
            let changes = buffer.changes_since(version).expect("logged");
            let runs = Run::split(&changes, Span::bytes);
            for offset in (0..=len).step_by(1 + rng.below(3)) {
                assert_eq!(
                    map_offset(offset, &runs),
                    map_one_at_a_time(offset, &changes),
                    "offset {offset} through {changes:?}"
                );
            }
        }
    }

    fn chip_at(offset: usize, len: usize) -> Chip {
        Chip {
            offset,
            len,
            label: "x".to_owned(),
            look: ChipLook {
                icon: SharedString::default(),
                tint: vireo_ui::gpui::hsla(0.0, 0.0, 0.0, 1.0),
                tone: ChipTone::Normal,
                tip: SharedString::default(),
            },
        }
    }

    #[test]
    fn chips_follow_edits_and_go_when_their_words_are_touched() {
        let mut buffer = Buffer::new(
            "ab [x](<y>) cd
ef [z](<w>)
",
        );
        let mut inlays = Inlays::default();
        assert!(inlays.set_chips(
            &buffer,
            buffer.version(),
            vec![chip_at(3, 8), chip_at(18, 8)]
        ));
        // The same chips again change nothing, so the shaped lines are kept.
        let generation = inlays.generation();
        assert!(!inlays.set_chips(
            &buffer,
            buffer.version(),
            vec![chip_at(3, 8), chip_at(18, 8)]
        ));
        assert_eq!(inlays.generation(), generation);
        // Typing before them moves them.
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "// c
"
                .to_owned(),
            }])
            .expect("edit");
        inlays.sync(&buffer);
        let places: Vec<_> = inlays.chips().iter().map(|c| (c.offset, c.len)).collect();
        assert_eq!(places, [(8, 8), (23, 8)]);
        // Typing inside the words of the first one takes it away, and not the other.
        buffer
            .edit(vec![Edit {
                range: 12..12,
                text: "!".to_owned(),
            }])
            .expect("edit");
        inlays.sync(&buffer);
        let places: Vec<_> = inlays.chips().iter().map(|c| (c.offset, c.len)).collect();
        assert_eq!(places, [(24, 8)]);
        // Typing right after one leaves it be.
        buffer
            .edit(vec![Edit {
                range: 32..32,
                text: " more".to_owned(),
            }])
            .expect("edit");
        inlays.sync(&buffer);
        assert_eq!(inlays.chips().len(), 1);
    }

    #[test]
    fn a_line_gets_its_chips_hiding_their_words() {
        let buffer = Buffer::new(
            "ab [x](<y>) cd
[z](<w>) and [q](<r>)
",
        );
        let mut inlays = Inlays::default();
        inlays.set_chips(
            &buffer,
            buffer.version(),
            vec![chip_at(3, 8), chip_at(15, 8), chip_at(28, 8)],
        );
        let first = inlays.line(buffer.rope(), 0);
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].column, first[0].replaces), (3, 8));
        assert_eq!(
            first[0].text, "  x ",
            "an icon's room, the label and an edge"
        );
        let second = inlays.line(buffer.rope(), 1);
        let columns: Vec<_> = second.iter().map(|hint| hint.column).collect();
        assert_eq!(columns, [0, 13]);
        // A chip that runs on past the end of its line is not drawn.
        inlays.set_chips(&buffer, buffer.version(), vec![chip_at(12, 8)]);
        assert_eq!(inlays.line(buffer.rope(), 0).len(), 0);
    }

    #[test]
    fn a_suggestion_is_one_hint_without_a_background_at_the_cursor() {
        let buffer = Buffer::new("let x = \nnext\n");
        let mut inlays = Inlays::default();
        assert!(inlays.set_ghost(&buffer, 8, Some("compute()".to_owned())));
        let line = inlays.line(buffer.rope(), 0);
        assert_eq!(line.len(), 1);
        assert!(line[0].ghost && line[0].trailing);
        assert_eq!((line[0].column, line[0].text.as_str()), (8, "compute()"));
        assert_eq!(line[0].pill, 0..0);
        assert_eq!(inlays.line(buffer.rope(), 1), Vec::new());
        // The same suggestion again changes nothing.
        let generation = inlays.generation();
        assert!(!inlays.set_ghost(&buffer, 8, Some("compute()".to_owned())));
        assert_eq!(inlays.generation(), generation);
    }

    #[test]
    fn a_suggestion_of_several_lines_shows_the_first_and_counts_the_rest() {
        let line = LineHint::of_ghost("one\ntwo\nthree\n", 0);
        assert_eq!(line.text, "one \u{2026} +2 lines");
        let one_more = LineHint::of_ghost("one\ntwo\n", 0);
        assert_eq!(one_more.text, "one \u{2026} +1 line");
        let single = LineHint::of_ghost("one\n", 0);
        assert_eq!(single.text, "one");
    }

    #[test]
    fn an_edit_takes_the_suggestion_away() {
        let mut buffer = Buffer::new("let x = ");
        let mut inlays = Inlays::default();
        inlays.set_ghost(&buffer, 8, Some("1;".to_owned()));
        buffer
            .edit(vec![Edit {
                range: 8..8,
                text: "1".to_owned(),
            }])
            .expect("an edit that fits");
        inlays.sync(&buffer);
        assert_eq!(inlays.ghost(), None);
        assert!(!inlays.set_ghost(&buffer, 9, None));
    }

    #[test]
    fn a_blank_suggestion_is_none() {
        let buffer = Buffer::new("x");
        let mut inlays = Inlays::default();
        assert!(!inlays.set_ghost(&buffer, 1, Some("  \n".to_owned())));
        assert_eq!(inlays.ghost(), None);
    }
}
