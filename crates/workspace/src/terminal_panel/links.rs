//! Links in the output: underlined under the pointer while the open key is
//! held, and followed by a click.

use std::ops::Range;
use std::path::PathBuf;

use vireo_links::{LinkTarget, PathLink};
use vireo_ui::gpui::{Context, Pixels, Point, px};
use vireo_ui::zoom::{hairline, snap, zoomed};

use super::metrics::Span;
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
        let found = vireo_links::link_at(text.text(), text.byte_at(column)?)?;
        // The system would run a file that a program printed the address of.
        if matches!(&found.target, LinkTarget::Url(url) if url.starts_with("file://")) {
            return None;
        }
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
    pub(super) fn hover_underline(&self) -> Option<Span> {
        let hover = self.hover.as_ref()?;
        let cells = self.metrics.cells(
            f32::from(hover.line),
            f32::from(hover.columns.start),
            f32::from(hover.columns.end - hover.columns.start),
        );
        let height = hairline().as_f32();
        Some(Span {
            top: snap(px(cells.top + cells.height - zoomed(3.0).as_f32())).as_f32(),
            height,
            ..cells
        })
    }
}
