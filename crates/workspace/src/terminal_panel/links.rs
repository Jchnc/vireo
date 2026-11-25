//! Links in the output: underlined under the pointer while the open key is
//! held, and followed by a click.

use std::ops::Range;
use std::path::PathBuf;

use vireo_terminal::{LinkTarget, PathLink};
use vireo_ui::gpui::{Context, Pixels, Point};

use super::{TerminalPanel, TerminalPanelEvent};

/// The link the pointer is over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HoverLink {
    /// Viewport line it is on.
    pub line: u16,
    /// Cells it covers.
    pub columns: Range<u16>,
    target: LinkTarget,
}

impl TerminalPanel {
    /// Follows the pointer: `position` is `None` once it left the panel, and
    /// `open_key` whether the key that makes links live is held.
    pub(super) fn update_hover(
        &mut self,
        position: Option<Point<Pixels>>,
        open_key: bool,
        cx: &mut Context<Self>,
    ) {
        self.pointer = position;
        let hover = position
            .filter(|_| open_key)
            .and_then(|position| self.link_under(position));
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
    }

    /// The link at `position`, when it leads somewhere.
    fn link_under(&self, position: Point<Pixels>) -> Option<HoverLink> {
        let (line, column) = self.cell_inside(position)?;
        let text = self.active_terminal()?.viewport_line(line)?;
        let found = vireo_terminal::link_at(text.text(), text.byte_at(column)?)?;
        let hover = HoverLink {
            line: u16::try_from(line).ok()?,
            columns: text.cells_of(found.range),
            target: found.target,
        };
        // The same link as a moment ago was already checked.
        if self.hover.as_ref() == Some(&hover) {
            return Some(hover);
        }
        match &hover.target {
            LinkTarget::Url(_) => Some(hover),
            LinkTarget::Path(path) => self.existing_file(path).map(|_| hover),
        }
    }

    /// The file `link` names, if there is one on disk.
    fn existing_file(&self, link: &PathLink) -> Option<PathBuf> {
        let base = self
            .options
            .working_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())?;
        let path = link.resolve(&base);
        path.is_file().then_some(path)
    }

    /// Follows the link under `position`; whether there was one.
    pub(super) fn open_link_at(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(hover) = self.link_under(position) else {
            return false;
        };
        match hover.target {
            LinkTarget::Url(url) => vireo_ui::link::open(&url, cx),
            LinkTarget::Path(link) => {
                if let Some(path) = self.existing_file(&link) {
                    cx.emit(TerminalPanelEvent::OpenFile {
                        path,
                        line: link.line,
                        column: link.column,
                    });
                }
            }
        }
        true
    }

    /// The underline drawn below the hovered link, over the grid.
    pub(super) fn hover_underline(&self) -> Option<(f32, f32, f32)> {
        let hover = self.hover.as_ref()?;
        let metrics = &self.metrics;
        let left = f32::from(hover.columns.start) * metrics.cell_width;
        let width = f32::from(hover.columns.end - hover.columns.start) * metrics.cell_width;
        let top = (f32::from(hover.line) + 1.0) * metrics.line_height - 3.0;
        Some((left, top, width))
    }
}
