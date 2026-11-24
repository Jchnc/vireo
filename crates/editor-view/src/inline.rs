//! Inline diagnostics: what a line says about itself after its text.
//!
//! A line with diagnostics writes the most serious one after its end, with
//! the count of the others. Which diagnostics count is the plain logic of
//! [`summaries`]; drawing and the pointer live in `element::inline`.

use std::ops::Range;

use vireo_editor_core::Point as BufferPoint;
use vireo_ui::gpui::{Bounds, Pixels, Point};

use crate::appearance::InlineDiagnostics;
use crate::features::{Diagnostic, Severity};
use crate::rows::Visible;
use crate::view::EditorView;

/// The most characters of a message that are shaped; the view edge cuts
/// what is longer anyway.
const MAX_CHARS: usize = 300;

/// What one line writes after its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    /// The line, counted from 0.
    pub row: usize,
    /// Seriousness of the diagnostic written, which picks the color.
    pub severity: Severity,
    /// The first line of its message.
    pub message: String,
    /// Where that diagnostic is, for the hover popup it opens.
    pub range: Range<usize>,
    /// How many other diagnostics start on the line.
    pub more: usize,
}

impl Summary {
    /// The words as written, `message (+2)`.
    pub(crate) fn text(&self) -> String {
        match self.more {
            0 => self.message.clone(),
            more => format!("{} (+{more})", self.message),
        }
    }
}

/// The first line of `message`, trimmed and kept short.
fn headline(message: &str) -> String {
    let first = message.lines().map(str::trim).find(|line| !line.is_empty());
    first.unwrap_or_default().chars().take(MAX_CHARS).collect()
}

/// What each line of `found`, as `(line, diagnostic)` pairs of the
/// diagnostics that start there, writes: its most serious diagnostic, the
/// first of equals, and how many others there are. In line order.
pub(crate) fn summaries<'a>(
    found: impl IntoIterator<Item = (usize, &'a Diagnostic)>,
) -> Vec<Summary> {
    let mut by_row: Vec<(usize, &Diagnostic, usize)> = Vec::new();
    for (row, diagnostic) in found {
        match by_row.iter_mut().find(|(at, ..)| *at == row) {
            Some((_, best, count)) => {
                *count += 1;
                if (diagnostic.severity, diagnostic.range.start) < (best.severity, best.range.start)
                {
                    *best = diagnostic;
                }
            }
            None => by_row.push((row, diagnostic, 1)),
        }
    }
    by_row.sort_by_key(|(row, ..)| *row);
    by_row
        .into_iter()
        .map(|(row, diagnostic, count)| Summary {
            row,
            severity: diagnostic.severity,
            message: headline(&diagnostic.message),
            range: diagnostic.range.clone(),
            more: count - 1,
        })
        .collect()
}

/// What the view keeps of the diagnostics written after lines.
#[derive(Default)]
pub(crate) struct InlineState {
    /// Where each was drawn last frame, with the range of its diagnostic,
    /// for the pointer.
    pub hits: Vec<(Bounds<Pixels>, Range<usize>)>,
}

impl EditorView {
    /// What each visible line writes after its text, under the setting that
    /// says which diagnostics count. Lines folded into a header write
    /// nothing: the fold's pill closes them.
    pub(crate) fn line_summaries(&self, rows: &Visible) -> Vec<Summary> {
        let mode = self.appearance.inline_diagnostics;
        let Some((first, last)) = rows.bounds().filter(|_| mode != InlineDiagnostics::Off) else {
            return Vec::new();
        };
        let buffer = self.editor.buffer();
        let from = buffer.rope().line_to_byte(first);
        let to = buffer.point_to_offset(BufferPoint {
            row: last,
            column: usize::MAX,
        });
        let diagnostics = self.features.current(&buffer);
        summaries(
            diagnostics
                .iter()
                .filter(|diagnostic| {
                    mode.shows(diagnostic.severity) && (from..=to).contains(&diagnostic.range.start)
                })
                .filter_map(|diagnostic| {
                    let row = buffer.offset_to_point(diagnostic.range.start).row;
                    (rows.contains(row) && self.folds.folded_at(row).is_none())
                        .then_some((row, diagnostic))
                }),
        )
    }

    /// The diagnostic whose written message is under `position`.
    pub(crate) fn inline_hit_at(&self, position: Point<Pixels>) -> Option<Range<usize>> {
        self.inline
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, range)| range.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::DiagnosticDetails;

    fn diagnostic(start: usize, severity: Severity, message: &str) -> Diagnostic {
        Diagnostic {
            range: start..start + 1,
            severity,
            message: message.to_owned(),
            source: None,
            code: None,
            code_url: None,
            details: DiagnosticDetails::default(),
        }
    }

    #[test]
    fn a_line_writes_its_most_serious_diagnostic() {
        let warning = diagnostic(4, Severity::Warning, "unused variable");
        let error = diagnostic(9, Severity::Error, "mismatched types");

        let lines = summaries([(3, &warning), (3, &error)]);

        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].message, "mismatched types");
        assert_eq!(lines[0].severity, Severity::Error);
        assert_eq!(lines[0].range, 9..10);
        assert_eq!(lines[0].more, 1);
        assert_eq!(lines[0].text(), "mismatched types (+1)");
    }

    #[test]
    fn equals_are_told_apart_by_where_they_start() {
        let late = diagnostic(20, Severity::Warning, "late");
        let early = diagnostic(2, Severity::Warning, "early");
        let middle = diagnostic(8, Severity::Warning, "middle");

        let lines = summaries([(0, &late), (0, &early), (0, &middle)]);

        assert_eq!(lines[0].message, "early");
        assert_eq!(lines[0].text(), "early (+2)");
    }

    #[test]
    fn lines_come_in_order_whatever_the_order_found() {
        let a = diagnostic(0, Severity::Hint, "a");
        let b = diagnostic(0, Severity::Hint, "b");
        let c = diagnostic(0, Severity::Hint, "c");

        let rows: Vec<usize> = summaries([(7, &a), (2, &b), (5, &c)])
            .iter()
            .map(|line| line.row)
            .collect();

        assert_eq!(rows, [2, 5, 7]);
        assert_eq!(summaries([]), Vec::<Summary>::new());
    }

    #[test]
    fn only_the_first_line_of_a_message_is_written() {
        let long = diagnostic(0, Severity::Error, "\n  expected `u32`\n  found `&str`\n");

        let lines = summaries([(0, &long)]);

        assert_eq!(lines[0].message, "expected `u32`");
        assert_eq!(lines[0].text(), "expected `u32`");
    }

    #[test]
    fn a_huge_message_is_cut_before_it_is_shaped() {
        let huge = diagnostic(0, Severity::Error, &"x".repeat(MAX_CHARS * 3));

        assert_eq!(summaries([(0, &huge)])[0].message.len(), MAX_CHARS);
    }
}
