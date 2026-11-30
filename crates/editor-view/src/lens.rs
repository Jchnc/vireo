//! Code lenses: clickable text after the line of a declaration, such as the number of places
//! that use it or a button that runs it.
//!
//! The view draws what it is given and reports the click; what the lenses say and what a click
//! does belongs to the window around it. Lenses follow the text through edits and stay on their
//! lines until they are set again.

use std::collections::HashSet;
use std::sync::Arc;

use vireo_ui::gpui::{Bounds, Context, Pixels, Point};

use crate::runs::map_line;
use crate::view::{EditorEvent, EditorView};

/// The most lenses one line shows; the rest is cut.
const MAX_PER_LINE: usize = 6;

/// What a line says in lenses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLens {
    /// The line, from zero, in the text of the version the lenses were set for.
    pub line: usize,
    /// The text of each lens, left to right.
    pub titles: Vec<String>,
}

/// What the view keeps about lenses.
#[derive(Default)]
pub(crate) struct Lenses {
    /// Sorted by line, at the text of buffer `version`.
    set: Arc<[CodeLens]>,
    version: u64,
    /// The lens the pointer is over: the entry of the set and the title in it.
    pub hovered: Option<(usize, usize)>,
    /// Where each lens was drawn last frame.
    pub hits: Vec<(Bounds<Pixels>, (usize, usize))>,
    /// The lines that have lenses now, which other text after a line leaves alone.
    pub lines: HashSet<usize>,
}

impl Lenses {
    /// The lenses with the lines they are on now: each entry's index in the set, and its line.
    /// Lenses on lines an edit rewrote are left out.
    pub(crate) fn placed(&self, changes: &[vireo_editor_core::TextChange]) -> Vec<(usize, usize)> {
        self.set
            .iter()
            .enumerate()
            .filter_map(|(index, lens)| Some((index, map_line(lens.line, changes)?)))
            .collect()
    }

    /// What entry `index` says.
    pub(crate) fn titles(&self, index: usize) -> &[String] {
        self.set.get(index).map_or(&[], |lens| &lens.titles)
    }
}

impl EditorView {
    /// Shows `lenses`, given for buffer `version`, in place of what was shown.
    pub fn set_code_lenses(
        &mut self,
        version: u64,
        mut lenses: Vec<CodeLens>,
        cx: &mut Context<Self>,
    ) {
        for lens in &mut lenses {
            lens.titles.retain(|title| !title.trim().is_empty());
            lens.titles.truncate(MAX_PER_LINE);
        }
        lenses.retain(|lens| !lens.titles.is_empty());
        lenses.sort_by_key(|lens| lens.line);
        if *self.lens.set == lenses[..] && self.lens.version == version {
            return;
        }
        self.lens.set = lenses.into();
        self.lens.version = version;
        self.lens.hovered = None;
        cx.notify();
    }

    /// The lenses and the lines they are on in the text as it is now.
    pub(crate) fn placed_lenses(&self) -> Vec<(usize, usize)> {
        if self.lens.set.is_empty() {
            return Vec::new();
        }
        let changes = self
            .editor
            .buffer()
            .changes_since(self.lens.version)
            .unwrap_or_default();
        self.lens.placed(&changes)
    }

    /// The lens at `position`: its entry and its title.
    pub(crate) fn lens_hit(&self, position: Point<Pixels>) -> Option<(usize, usize)> {
        self.lens
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, lens)| *lens)
    }

    /// Remembers which lens the pointer is over, which is drawn lit.
    pub(crate) fn track_lens_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let over = self.lens_hit(position);
        if over != self.lens.hovered {
            self.lens.hovered = over;
            cx.notify();
        }
    }

    /// A click on a lens: the window is told which.
    pub(crate) fn click_lens(&mut self, (entry, item): (usize, usize), cx: &mut Context<Self>) {
        self.dismiss_popups(cx);
        cx.emit(EditorEvent::CodeLensClicked { entry, item });
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::{Buffer, Edit};

    use super::*;

    fn lens(line: usize) -> CodeLens {
        CodeLens {
            line,
            titles: vec!["2 uses".to_owned()],
        }
    }

    #[test]
    fn lenses_follow_the_lines_through_edits() {
        let mut buffer = Buffer::new("a\nb\nc\n");
        let version = buffer.version();
        let lenses = Lenses {
            set: vec![lens(1), lens(2)].into(),
            version,
            ..Lenses::default()
        };
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "new\n".to_owned(),
            }])
            .expect("an edit that fits");
        let changes = buffer.changes_since(version).expect("history");
        assert_eq!(lenses.placed(&changes), [(0, 2), (1, 3)]);
    }

    #[test]
    fn a_lens_on_a_rewritten_line_is_left_out() {
        let mut buffer = Buffer::new("a\nb\nc\n");
        let version = buffer.version();
        let lenses = Lenses {
            set: vec![lens(1)].into(),
            version,
            ..Lenses::default()
        };
        buffer
            .edit(vec![Edit {
                range: 0..3,
                text: "x".to_owned(),
            }])
            .expect("an edit that fits");
        let changes = buffer.changes_since(version).expect("history");
        assert_eq!(lenses.placed(&changes), []);
    }
}
