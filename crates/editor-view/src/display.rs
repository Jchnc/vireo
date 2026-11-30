//! Mapping between the byte columns of a source line and the text shown for
//! it, in which tabs are widened and inlay hints inserted, or a hidden value
//! is drawn as bullets.

use std::ops::Range;

use unicode_width::UnicodeWidthChar as _;
use vireo_ui::gpui::SharedString;

use crate::geometry::TabMap;
use crate::inlays::{ChipLook, LineHint};

/// Which side of the hints anchored at a column a position is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// Before them, where a range that ends at the column ends.
    Before,
    /// After them, where a range that starts at the column starts.
    After,
    /// Where the caret goes: before the hints that follow the text before
    /// the column when there are any, otherwise after the hints that lead
    /// the text after it. The caret is never inside a hint.
    Caret,
}

/// A hint placed in the display text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Inserted {
    /// Byte index in the tab-expanded text it was inserted at.
    at: usize,
    /// How many bytes of the tab-expanded text after `at` it stands for and hides: none for a
    /// hint, the words of a chip for a chip.
    skip: usize,
    /// How a chip is drawn, for a chip.
    pub look: Option<ChipLook>,
    /// Byte range of the hint in the display text.
    pub range: Range<usize>,
    /// Byte range of the display text its background covers.
    pub pill: Range<usize>,
    /// The whole label, when the display text shows it shortened.
    pub full: Option<SharedString>,
    trailing: bool,
    /// Whether it is the suggestion after the cursor.
    pub ghost: bool,
}

/// What replaces each character of a hidden value, one for each column it
/// takes.
const BULLET: char = '\u{2022}';

/// A stretch of text shown as bullets, one for each column of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hidden {
    /// Byte range in the tab-expanded text.
    source: Range<usize>,
    /// Byte range in the display text.
    shown: Range<usize>,
    /// For each character of the source, in order: where it starts in the
    /// source and where its bullets start in the display text, both
    /// counted from the start of their ranges.
    chars: Vec<(usize, usize)>,
}

/// Source line to display text: tabs become spaces up to the next stop, and
/// hints are inserted at their columns or a hidden value replaced by bullets.
/// Lines without any map by identity and store nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DisplayMap {
    tabs: TabMap,
    /// In display order.
    hints: Vec<Inserted>,
    /// A line has hints or a hidden value, not both.
    hidden: Option<Hidden>,
}

impl Inserted {
    /// Byte index in the tab-expanded text the hint was inserted at.
    pub(crate) fn at(&self) -> usize {
        self.at
    }

    /// How many bytes of the tab-expanded text after [`Self::at`] it hides.
    pub(crate) fn skip(&self) -> usize {
        self.skip
    }
}

impl DisplayMap {
    /// Inserts `hints` into `text`, which `tabs` expanded from the source
    /// line, and returns the display text. Hints must be sorted by column;
    /// those that fall outside the text are left out.
    pub(crate) fn new(text: String, tabs: TabMap, hints: &[LineHint]) -> (String, Self) {
        if hints.is_empty() {
            return (
                text,
                Self {
                    tabs,
                    hints: Vec::new(),
                    hidden: None,
                },
            );
        }
        let extra: usize = hints.iter().map(|hint| hint.text.len()).sum();
        let mut out = String::with_capacity(text.len() + extra);
        let mut placed = Vec::with_capacity(hints.len());
        let mut copied = 0;
        for hint in hints {
            let at = tabs.to_display(hint.column);
            let end = if hint.replaces > 0 {
                tabs.to_display(hint.column + hint.replaces).min(text.len())
            } else {
                at
            };
            if at < copied
                || at > text.len()
                || !text.is_char_boundary(at)
                || !text.is_char_boundary(end)
            {
                continue;
            }
            out.push_str(&text[copied..at]);
            copied = end;
            let start = out.len();
            out.push_str(&hint.text);
            placed.push(Inserted {
                at,
                skip: end - at,
                look: hint.look.clone(),
                range: start..out.len(),
                pill: start + hint.pill.start..start + hint.pill.end,
                full: hint.full.clone(),
                trailing: hint.trailing,
                ghost: hint.ghost,
            });
        }
        out.push_str(&text[copied..]);
        (
            out,
            Self {
                tabs,
                hints: placed,
                hidden: None,
            },
        )
    }

    /// Replaces the text at `columns`, a byte range of the source line, by
    /// bullets, and returns the display text. A line with a hidden value shows
    /// no hints.
    pub(crate) fn hiding(text: &str, tabs: TabMap, columns: Range<usize>) -> (String, Self) {
        let start = tabs.to_display(columns.start).min(text.len());
        let end = tabs.to_display(columns.end).min(text.len());
        if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return (
                text.to_owned(),
                Self {
                    tabs,
                    ..Self::default()
                },
            );
        }
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..start]);
        let chars = text[start..end]
            .char_indices()
            .map(|(at, ch)| {
                let bullets = (at, out.len() - start);
                out.extend(std::iter::repeat_n(BULLET, ch.width().unwrap_or(0)));
                bullets
            })
            .collect();
        let shown = start..out.len();
        out.push_str(&text[end..]);
        (
            out,
            Self {
                tabs,
                hints: Vec::new(),
                hidden: Some(Hidden {
                    source: start..end,
                    shown,
                    chars,
                }),
            },
        )
    }

    /// Where byte `expanded` of the tab-expanded text is in the display text:
    /// the bullets move it, and inside a hidden value it is the start of the
    /// bullets of the character it is in.
    pub(crate) fn after_hiding(&self, expanded: usize) -> usize {
        let Some(value) = &self.hidden else {
            return expanded;
        };
        if expanded >= value.source.end {
            expanded - value.source.len() + value.shown.len()
        } else if expanded > value.source.start {
            let at = expanded - value.source.start;
            let index = value.chars.partition_point(|&(start, _)| start <= at);
            value.shown.start + value.chars[index.saturating_sub(1)].1
        } else {
            expanded
        }
    }

    /// The byte of the tab-expanded text that display byte `display` is, the
    /// inverse of [`Self::after_hiding`]. Inside a hidden value it is the
    /// nearer edge of the character whose bullets it is in.
    fn before_hiding(&self, display: usize) -> usize {
        let Some(value) = &self.hidden else {
            return display;
        };
        if display >= value.shown.end {
            display - value.shown.len() + value.source.len()
        } else if display > value.shown.start {
            let at = display - value.shown.start;
            let index = value
                .chars
                .partition_point(|&(_, bullets)| bullets <= at)
                .saturating_sub(1);
            let (start, bullets) = value.chars[index];
            let (next, next_bullets) = value
                .chars
                .get(index + 1)
                .copied()
                .unwrap_or((value.source.len(), value.shown.len()));
            let edge = if (at - bullets) * 2 < next_bullets - bullets {
                start
            } else {
                next
            };
            value.source.start + edge
        } else {
            display
        }
    }

    /// The tab-expanded text and the display text of the hidden value.
    pub(crate) fn hidden_range(&self) -> Option<(Range<usize>, Range<usize>)> {
        self.hidden
            .as_ref()
            .map(|value| (value.source.clone(), value.shown.clone()))
    }

    /// The hints in the display text.
    pub(crate) fn hints(&self) -> &[Inserted] {
        &self.hints
    }

    /// Display byte index of source byte column `column`.
    pub(crate) fn to_display(&self, column: usize, side: Side) -> usize {
        let expanded = self.tabs.to_display(column);
        if self.hidden.is_some() {
            return self.after_hiding(expanded);
        }
        let hints = || self.hints.iter().filter(|hint| hint.skip == 0);
        let anchored = || hints().filter(|hint| hint.at == expanded);
        let length = |hint: &Inserted| hint.range.len();
        let mut shift: usize = hints().filter(|hint| hint.at < expanded).map(length).sum();
        let after = match side {
            Side::Before => false,
            Side::After => true,
            Side::Caret => !anchored().any(|hint| hint.trailing),
        };
        if after {
            shift += anchored().map(length).sum::<usize>();
        }
        // The words a chip stands for take no room, and the chip takes its own.
        let mut removed = 0;
        for (index, chip) in self
            .hints
            .iter()
            .enumerate()
            .filter(|(_, hint)| hint.skip > 0)
        {
            if expanded >= chip.at + chip.skip {
                removed += chip.skip;
                shift += chip.range.len();
            } else if expanded > chip.at {
                // Inside them is the nearer edge of the chip.
                let (added, hidden) = self.hints[..index]
                    .iter()
                    .fold((0, 0), |(added, hidden), hint| {
                        (added + hint.range.len(), hidden + hint.skip)
                    });
                let start = chip.at + added - hidden;
                let end = (expanded - chip.at) * 2 >= chip.skip;
                return if end { start + chip.range.len() } else { start };
            }
        }
        expanded + shift - removed
    }

    /// Source byte column for display byte index `display`. Anywhere in a
    /// hint is its anchor; an index inside a tab snaps to its nearer edge.
    pub(crate) fn to_source(&self, display: usize) -> usize {
        if self.hidden.is_some() {
            return self.tabs.to_source(self.before_hiding(display));
        }
        let (mut shift, mut removed) = (0, 0);
        for hint in &self.hints {
            if display <= hint.range.start {
                break;
            }
            if hint.skip > 0 {
                if display < hint.range.end {
                    // Inside a chip is the nearer edge of the words it stands for.
                    let end = (display - hint.range.start) * 2 >= hint.range.len();
                    let at = if end { hint.at + hint.skip } else { hint.at };
                    return self.tabs.to_source(at);
                }
                removed += hint.skip;
            } else if display <= hint.range.end {
                return self.tabs.to_source(hint.at);
            }
            shift += hint.range.len();
        }
        self.tabs.to_source(display - shift + removed)
    }
}

#[cfg(test)]
mod tests {
    use crate::geometry::expand_tabs;
    use crate::inlays::{InlayHint, InlayKind, Inlays};

    use super::*;

    /// The display text and map of `line` with hints `(column, label, kind)`.
    fn display(line: &str, hints: &[(usize, &str, InlayKind)]) -> (String, DisplayMap) {
        let buffer = vireo_editor_core::Buffer::new(line);
        let mut inlays = Inlays::default();
        inlays.set(
            &buffer,
            buffer.version(),
            hints
                .iter()
                .map(|(offset, label, kind)| InlayHint {
                    offset: *offset,
                    label: (*label).to_owned(),
                    kind: *kind,
                    padding_left: false,
                    padding_right: false,
                })
                .collect(),
        );
        let (text, tabs) = expand_tabs(line, 4);
        DisplayMap::new(text, tabs, &inlays.line(buffer.rope(), 0))
    }

    const TYPE: InlayKind = InlayKind::Type;
    const PARAM: InlayKind = InlayKind::Parameter;

    #[test]
    fn hints_are_inserted_at_their_columns() {
        let (text, map) = display("let x = f(1);", &[(5, ": u8", TYPE), (10, "n:", PARAM)]);
        assert_eq!(text, "let x: u8 = f(n:1);");
        assert_eq!(map.hints()[0].range, 5..9);
        assert_eq!(map.hints()[1].range, 14..16);
    }

    #[test]
    fn columns_map_around_hints_on_their_side() {
        let (_, map) = display("let x = f(1);", &[(5, ": u8", TYPE), (10, "n:", PARAM)]);
        // Before the first hint nothing moves.
        assert_eq!(map.to_display(4, Side::Caret), 4);
        // A trailing hint is after the caret and a range start, before an end.
        assert_eq!(map.to_display(5, Side::Caret), 5);
        assert_eq!(map.to_display(5, Side::Before), 5);
        assert_eq!(map.to_display(5, Side::After), 9);
        // A leading hint is before the caret as well as before a range start.
        assert_eq!(map.to_display(10, Side::Caret), 16);
        assert_eq!(map.to_display(10, Side::Before), 14);
        assert_eq!(map.to_display(10, Side::After), 16);
        assert_eq!(map.to_display(11, Side::Caret), 17);
    }

    #[test]
    fn the_caret_stays_before_a_trailing_hint_even_beside_a_leading_one() {
        let (text, map) = display("ab", &[(1, ": t", TYPE), (1, "p:", PARAM)]);
        assert_eq!(text, "a: tp:b");
        assert_eq!(map.to_display(1, Side::Caret), 1);
        assert_eq!(map.to_display(1, Side::After), 6);
        assert_eq!(map.to_display(1, Side::Before), 1);
    }

    #[test]
    fn display_indices_map_back_and_hints_map_to_their_anchor() {
        let (_, map) = display("let x = f(1);", &[(5, ": u8", TYPE), (10, "n:", PARAM)]);
        for column in [0, 4, 5, 9, 10, 12] {
            let shown = map.to_display(column, Side::After);
            assert_eq!(map.to_source(shown), column, "column {column}");
        }
        // Every index of a hint, its edges included, is its anchor.
        for index in 5..=9 {
            assert_eq!(map.to_source(index), 5, "index {index}");
        }
        for index in 14..=16 {
            assert_eq!(map.to_source(index), 10, "index {index}");
        }
        assert_eq!(map.to_source(17), 11);
    }

    #[test]
    fn hints_compose_with_tabs() {
        // The tab is 4 columns, then "x" and a hint after it.
        let (text, map) = display("\tx = 1", &[(2, ": T", TYPE)]);
        assert_eq!(text, "    x: T = 1");
        assert_eq!(map.to_display(1, Side::Caret), 4);
        assert_eq!(map.to_display(2, Side::Caret), 5);
        assert_eq!(map.to_display(2, Side::After), 8);
        assert_eq!(map.to_display(3, Side::Caret), 9);
        assert_eq!(map.to_source(9), 3);
        assert_eq!(map.to_source(6), 2);
        assert_eq!(map.to_source(5), 2);
        // Inside the tab, the nearer edge as before.
        assert_eq!(map.to_source(1), 0);
        assert_eq!(map.to_source(3), 1);
    }

    #[test]
    fn a_hint_before_a_tab_lands_before_it() {
        let (text, map) = display("a\tb", &[(1, ": T", TYPE), (2, "p:", PARAM)]);
        assert_eq!(text, "a: T   p:b");
        assert_eq!(map.to_display(2, Side::After), 9);
        assert_eq!(map.to_source(9), 2);
    }

    #[test]
    fn hints_at_the_line_end_and_on_empty_lines() {
        let (text, map) = display("ab", &[(2, "// end", InlayKind::Other)]);
        assert_eq!(text, "ab// end");
        assert_eq!(map.to_display(2, Side::Caret), 2);
        assert_eq!(map.to_source(8), 2);
        let (text, map) = display("", &[(0, "p:", PARAM)]);
        assert_eq!(text, "p:");
        assert_eq!(map.to_display(0, Side::Caret), 2);
    }

    #[test]
    fn multibyte_text_keeps_hints_on_boundaries() {
        let (text, map) = display("é=1", &[(2, ": T", TYPE)]);
        assert_eq!(text, "é: T=1");
        assert_eq!(map.to_display(3, Side::Caret), 6);
        assert_eq!(map.to_source(6), 3);
    }

    #[test]
    fn lines_without_hints_map_like_their_tabs() {
        let (text, map) = display("a\tb", &[]);
        assert_eq!(text, "a   b");
        assert_eq!(map.to_display(2, Side::Caret), 4);
        assert_eq!(map.to_source(4), 2);
        assert_eq!(map.hints(), []);
    }

    #[test]
    fn the_pill_covers_the_label_without_its_padding() {
        let buffer = vireo_editor_core::Buffer::new("f(1)");
        let mut inlays = Inlays::default();
        inlays.set(
            &buffer,
            buffer.version(),
            vec![InlayHint {
                offset: 2,
                label: "n:".to_owned(),
                kind: PARAM,
                padding_left: true,
                padding_right: true,
            }],
        );
        let (text, tabs) = expand_tabs("f(1)", 4);
        let (text, map) = DisplayMap::new(text, tabs, &inlays.line(buffer.rope(), 0));
        assert_eq!(text, "f( n: 1)");
        assert_eq!(&text[map.hints()[0].pill.clone()], "n:");
        assert_eq!(map.hints()[0].range, 2..6);
    }

    /// The display text and map of `line` with the columns `hidden` replaced.
    fn hiding(line: &str, hidden: Range<usize>) -> (String, DisplayMap) {
        let (text, tabs) = expand_tabs(line, 4);
        DisplayMap::hiding(&text, tabs, hidden)
    }

    #[test]
    fn hidden_values_become_a_bullet_for_each_character() {
        let (text, map) = hiding("KEY=secret # c", 4..10);
        assert_eq!(
            text,
            "KEY=\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022} # c"
        );
        assert_eq!(map.hints(), []);
    }

    #[test]
    fn columns_map_through_hidden_values_and_back() {
        let (text, map) = hiding("K=ab c", 2..6);
        assert_eq!(text.chars().count(), 6);
        // Before the value nothing moves; the bullets are three bytes each.
        assert_eq!(map.to_display(2, Side::Caret), 2);
        assert_eq!(map.to_display(3, Side::Caret), 5);
        assert_eq!(map.to_display(6, Side::Caret), 14);
        for column in 2..=6 {
            let shown = map.to_display(column, Side::Caret);
            assert_eq!(map.to_source(shown), column, "column {column}");
        }
        // Inside a bullet the nearer edge wins.
        assert_eq!(map.to_source(3), 2);
        assert_eq!(map.to_source(4), 3);
    }

    #[test]
    fn wide_and_multibyte_characters_keep_their_columns() {
        // A two-column character gives two bullets, an accented one a single one.
        let (text, map) = hiding("K=\u{6f22}\u{e9}", 2..7);
        assert_eq!(text, "K=\u{2022}\u{2022}\u{2022}");
        assert_eq!(map.to_display(5, Side::Caret), 8);
        assert_eq!(map.to_source(8), 5);
        assert_eq!(map.to_display(7, Side::Caret), 11);
        assert_eq!(map.to_source(11), 7);
    }

    #[test]
    fn hiding_composes_with_tabs_and_text_after_the_value() {
        let (text, map) = hiding("\tK=ab # c", 3..5);
        assert_eq!(text, "    K=\u{2022}\u{2022} # c");
        assert_eq!(map.to_display(5, Side::Caret), 12);
        assert_eq!(map.to_source(12), 5);
        assert_eq!(map.to_display(8, Side::Caret), 15);
        assert_eq!(map.to_source(15), 8);
    }

    #[test]
    fn an_empty_line_and_no_hidden_columns_map_by_identity() {
        let (text, map) = hiding("", 0..0);
        assert_eq!(text, "");
        assert_eq!(map.to_display(0, Side::Caret), 0);
        let (text, map) = hiding("a=b", 3..3);
        assert_eq!(text, "a=b");
        assert_eq!(map.to_source(2), 2);
    }

    use crate::inlays::{Chip, ChipLook, ChipTone};

    /// The display text and map of `line` with chips `(offset, len, label)`.
    fn chipped(line: &str, chips: &[(usize, usize, &str)]) -> (String, DisplayMap) {
        let buffer = vireo_editor_core::Buffer::new(line);
        let mut inlays = Inlays::default();
        inlays.set_chips(
            &buffer,
            buffer.version(),
            chips
                .iter()
                .map(|(offset, len, label)| Chip {
                    offset: *offset,
                    len: *len,
                    label: (*label).to_owned(),
                    look: ChipLook {
                        icon: SharedString::default(),
                        tint: vireo_ui::gpui::hsla(0.0, 0.0, 0.0, 1.0),
                        tone: ChipTone::Normal,
                        tip: SharedString::default(),
                    },
                })
                .collect(),
        );
        let (text, tabs) = expand_tabs(line, 4);
        DisplayMap::new(text, tabs, &inlays.line(buffer.rope(), 0))
    }

    /// `fix ` and then 30 bytes of words that a chip stands for, then ` now`.
    const NOTE: &str = "fix [main.rs:3](<vireo-ref:a?line=3>) now";

    #[test]
    fn the_words_of_a_chip_are_shown_as_its_label() {
        let (text, map) = chipped(NOTE, &[(4, 33, "main.rs:3")]);
        assert_eq!(text, "fix   main.rs:3  now");
        let chip = &map.hints()[0];
        assert_eq!(chip.range, 4..16);
        assert_eq!(chip.skip(), 33);
    }

    #[test]
    fn columns_move_past_a_chip_as_one_character() {
        let (_, map) = chipped(NOTE, &[(4, 33, "main.rs:3")]);
        for side in [Side::Before, Side::After, Side::Caret] {
            assert_eq!(map.to_display(3, side), 3);
            // Before the chip, at its start, whichever side is asked.
            assert_eq!(map.to_display(4, side), 4);
            // After it, at its end.
            assert_eq!(map.to_display(37, side), 16);
            assert_eq!(map.to_display(41, side), 20);
        }
        // Inside the words is the nearer edge of the chip.
        assert_eq!(map.to_display(10, Side::Caret), 4);
        assert_eq!(map.to_display(30, Side::Caret), 16);
    }

    #[test]
    fn display_indices_map_back_through_a_chip() {
        let (_, map) = chipped(NOTE, &[(4, 33, "main.rs:3")]);
        assert_eq!(map.to_source(3), 3);
        assert_eq!(map.to_source(4), 4);
        assert_eq!(map.to_source(7), 4, "the first half of a chip is its start");
        assert_eq!(map.to_source(12), 37, "the second half is its end");
        assert_eq!(map.to_source(16), 37);
        assert_eq!(map.to_source(17), 38);
        assert_eq!(map.to_source(20), 41);
    }

    #[test]
    fn several_chips_and_a_hint_in_a_line_keep_their_places() {
        let line = "@[a](<x:1>) and [b](<x:2>)!";
        let (text, map) = chipped(line, &[(1, 10, "a"), (16, 10, "b")]);
        assert_eq!(text, "@  a  and   b !");
        // The `!` is the last byte of the source and of the display.
        assert_eq!(map.to_display(26, Side::Caret), 14);
        assert_eq!(map.to_source(14), 26);
        assert_eq!(map.to_display(11, Side::Caret), 5, "after the first chip");
    }

    #[test]
    fn a_chip_over_a_tab_keeps_its_place() {
        let (text, map) = chipped("	[a](<x:1>)", &[(1, 10, "a")]);
        assert_eq!(text, "      a ");
        assert_eq!(map.to_display(1, Side::Caret), 4);
        assert_eq!(map.to_display(11, Side::Caret), 8);
    }
}
