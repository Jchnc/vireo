//! Links in the text: web, file and mail addresses and file paths, which Ctrl+click (Cmd on
//! macOS) follows.
//!
//! Nothing is looked for until Ctrl is held. Then only the line under the pointer is read, once
//! for each version of the text, and a link counts only while the pointer is on its own text:
//! anywhere else a Ctrl+click still goes to the definition of the symbol. A path is a link
//! only once the window has said that a file is there, which it is asked when the pointer first
//! rests on the path.

use std::collections::HashMap;
use std::ops::Range;

use vireo_links::{Link, LinkTarget, PathLink, find_links};
use vireo_ui::gpui::{Context, MouseButton, MouseDownEvent, Pixels, Point, Window, px};

use crate::view::{EditorEvent, EditorView};
use vireo_editor_core::Point as BufferPoint;

/// The longest line that is searched for links, in bytes. A longer one, such as a minified
/// file, would make every move of the pointer a search of megabytes.
const MAX_LINE: usize = 16 * 1024;

/// What the window said about a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// The window was asked and has not answered.
    Asked,
    /// There is a file.
    Exists,
    /// There is none.
    Missing,
}

/// What a lookup of a path found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lookup {
    /// The answer is in: whether the file is there.
    Known(bool),
    /// The window was asked and has not answered yet.
    Pending,
    /// Nobody has asked: the caller is to.
    Ask,
}

/// The link the pointer is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hovered {
    /// Bytes of the text it covers.
    pub range: Range<usize>,
    /// What it leads to.
    pub target: LinkTarget,
}

/// The links of one line, kept while the text and the line stay as they are.
struct Line {
    row: usize,
    version: u64,
    links: Vec<Link>,
}

/// What the editor knows of the links in its text.
#[derive(Default)]
pub(crate) struct Links {
    line: Option<Line>,
    /// What the window said about the paths it was asked about, by the path as written.
    answers: HashMap<String, Answer>,
    /// The link the pointer is on while Ctrl is held.
    pub hovered: Option<Hovered>,
    /// Where the pointer was last seen while Ctrl was held.
    pointer: Option<Point<Pixels>>,
    /// How many lines have been searched, which a test reads to see the cache work.
    #[cfg(test)]
    scans: usize,
}

impl Links {
    /// The links of line `row` of the text at `version`, whose text `read` gives when they
    /// have to be found again.
    fn of_line(&mut self, row: usize, version: u64, read: impl FnOnce() -> String) -> &[Link] {
        let current = self
            .line
            .as_ref()
            .is_some_and(|line| line.row == row && line.version == version);
        if !current {
            let text = read();
            #[cfg(test)]
            {
                self.scans += 1;
            }
            let links = if text.len() > MAX_LINE {
                Vec::new()
            } else {
                find_links(text.trim_end_matches(['\r', '\n']))
            };
            self.line = Some(Line {
                row,
                version,
                links,
            });
        }
        self.line.as_ref().map_or(&[], |line| &line.links)
    }

    /// What is known of the file `link` names. The first time a path is looked up it is marked
    /// as asked about, and the caller is to ask.
    fn lookup(&mut self, link: &PathLink) -> Lookup {
        match self.answers.get(&link.path) {
            Some(Answer::Exists) => Lookup::Known(true),
            Some(Answer::Missing) => Lookup::Known(false),
            Some(Answer::Asked) => Lookup::Pending,
            None => {
                self.answers.insert(link.path.clone(), Answer::Asked);
                Lookup::Ask
            }
        }
    }

    /// Forgets the answers, which only hold while Ctrl is.
    fn forget(&mut self) {
        self.answers.clear();
        self.pointer = None;
    }
}

/// Whether the horizontal position `x` of the row `sub_row` of a line lies on one of `spans`,
/// the pieces of a link as the row layout gives them: the row, and where it starts and ends.
pub(crate) fn on_spans(spans: &[(usize, Pixels, Pixels)], sub_row: usize, x: Pixels) -> bool {
    spans
        .iter()
        .any(|(row, from, to)| *row == sub_row && *from <= x && x < (*to).max(*from + px(1.0)))
}

/// Whether a press does what a link asks, rather than what the editor does with it: it is a
/// press of the left button, with Ctrl (Cmd on macOS) held, on the text of a link and not on a
/// word or a line picked by a repeated click. `follow` follows the link under the pointer and
/// says whether there was one; it is only asked once the rest holds, so a click that is not
/// for a link costs nothing, and one off the link text is left to go to the definition.
pub(crate) fn follows_link(
    left: bool,
    secondary: bool,
    single: bool,
    follow: impl FnOnce() -> bool,
) -> bool {
    left && secondary && single && follow()
}

impl EditorView {
    /// Ctrl went down or up, or the pointer moved: finds the link under it while Ctrl is held
    /// and forgets it once it is not.
    pub(crate) fn track_link(
        &mut self,
        position: Option<Point<Pixels>>,
        held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !held {
            if self.links.hovered.take().is_some() {
                cx.notify();
            }
            self.links.forget();
            return;
        }
        self.links.pointer = position;
        let hovered = position.and_then(|position| self.link_under(position, window, cx));
        if hovered != self.links.hovered {
            self.links.hovered = hovered;
            cx.notify();
        }
    }

    /// The link whose text `position` is on, when it leads somewhere.
    pub(crate) fn link_under(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Hovered> {
        let layout = self.layout?;
        let x = self.text_x(position, layout);
        if !layout.bounds.contains(&position)
            || x < 0.0
            || self.over_minimap(position)
            || self.bar_at(position).is_some()
        {
            return None;
        }
        let (row, sub_row) = self.line_at(position, layout);
        let shaped = self.shaped_row(row, window)?;
        let column = shaped.column_at(sub_row, px(x));
        let (version, line_count) = {
            let buffer = self.editor.buffer();
            (buffer.version(), buffer.line_count())
        };
        if row >= line_count {
            return None;
        }
        let candidates: Vec<Link> = {
            let buffer = self.editor.buffer();
            self.links
                .of_line(row, version, || buffer.line(row).to_string())
                .iter()
                .filter(|link| link.range.start <= column && column <= link.range.end)
                .cloned()
                .collect()
        };
        let link = candidates
            .into_iter()
            .find(|link| on_spans(&shaped.spans(link.range.clone()), sub_row, px(x)))?;
        match &link.target {
            LinkTarget::Url(_) => {}
            LinkTarget::Path(path) => match self.links.lookup(path) {
                Lookup::Known(true) => {}
                Lookup::Known(false) | Lookup::Pending => return None,
                Lookup::Ask => {
                    cx.emit(EditorEvent::PathLinkProbe { link: path.clone() });
                    return None;
                }
            },
        }
        let buffer = self.editor.buffer();
        let start = buffer.point_to_offset(BufferPoint {
            row,
            column: link.range.start,
        });
        let end = buffer.point_to_offset(BufferPoint {
            row,
            column: link.range.end,
        });
        Some(Hovered {
            range: start..end,
            target: link.target,
        })
    }

    /// Tells the editor whether the file that `path` names, as the text writes it, is there. A
    /// path it was asked about is a link from then on, or never is.
    pub fn set_path_link(
        &mut self,
        path: &str,
        exists: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = if exists {
            Answer::Exists
        } else {
            Answer::Missing
        };
        if let Some(known) = self.links.answers.get_mut(path) {
            *known = answer;
        }
        if exists && self.links.pointer.is_some() {
            let pointer = self.links.pointer;
            self.track_link(pointer, true, window, cx);
        }
    }

    /// What a press with Ctrl (Cmd on macOS) held does at `offset`, which is the nearest
    /// place in the text to the pointer: a single click follows the link under the pointer, and
    /// when the pointer is not on the text of one goes to the definition. Whether the press
    /// was one of those; any other is a click in the text.
    pub(crate) fn press_secondary(
        &mut self,
        event: &MouseDownEvent,
        (offset, secondary, single): (usize, bool, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let left = event.button == MouseButton::Left;
        if follows_link(left, secondary, single, || {
            self.click_link(event.position, window, cx)
        }) {
            return true;
        }
        if !(single && secondary) {
            return false;
        }
        self.apply(window, cx, |editor| editor.set_cursor(offset, false));
        cx.emit(EditorEvent::DefinitionRequested { offset });
        true
    }

    /// Follows the link under `position` when there is one; whether there was.
    fn click_link(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(link) = self.link_under(position, window, cx) else {
            return false;
        };
        self.links.hovered = None;
        match link.target {
            LinkTarget::Url(target) => cx.emit(EditorEvent::LinkClicked { target }),
            LinkTarget::Path(link) => cx.emit(EditorEvent::PathLinkClicked { link }),
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(links: &mut Links, row: usize, version: u64, text: &str) -> Vec<Link> {
        links.of_line(row, version, || text.to_owned()).to_vec()
    }

    #[test]
    fn urls_are_found_in_comments_strings_and_markdown() {
        let mut links = Links::default();
        for (text, url) in [
            (
                "// see https://example.com/a?b=1 for more",
                "https://example.com/a?b=1",
            ),
            (
                "let u = \"http://localhost:8080/x\";",
                "http://localhost:8080/x",
            ),
            (
                "[docs](https://example.com/docs) and more",
                "https://example.com/docs",
            ),
            ("<mailto:me@example.com>", "mailto:me@example.com"),
            ("see <file:///home/me/a.txt>.", "file:///home/me/a.txt"),
        ] {
            let all = found(&mut links, 0, 0, text);
            assert_eq!(all.len(), 1, "{text}");
            assert_eq!(all[0].target, LinkTarget::Url(url.to_owned()), "{text}");
            links.line = None;
        }
    }

    #[test]
    fn a_path_with_a_position_is_one_link() {
        let mut links = Links::default();
        let all = found(&mut links, 3, 1, "error at src/main.rs:12:5 in the build");
        assert_eq!(all.len(), 1);
        let LinkTarget::Path(path) = &all[0].target else {
            panic!("a path");
        };
        assert_eq!(
            (path.path.as_str(), path.line, path.column),
            ("src/main.rs", Some(12), Some(5))
        );
        assert_eq!(
            &"error at src/main.rs:12:5 in the build"[all[0].range.clone()],
            "src/main.rs:12:5"
        );
    }

    #[test]
    fn plain_words_are_no_links() {
        let mut links = Links::default();
        assert_eq!(
            found(&mut links, 0, 0, "let answer = compute(first, second);"),
            Vec::new()
        );
    }

    #[test]
    fn a_line_is_read_once_for_each_version_of_the_text() {
        let mut links = Links::default();
        let text = "https://example.com";
        found(&mut links, 2, 7, text);
        found(&mut links, 2, 7, text);
        found(&mut links, 2, 7, text);
        assert_eq!(links.scans, 1);
        // Another line, or the same line after an edit, is read again.
        found(&mut links, 3, 7, text);
        found(&mut links, 3, 8, text);
        assert_eq!(links.scans, 3);
    }

    #[test]
    fn a_very_long_line_is_not_searched() {
        let mut links = Links::default();
        let text = format!("{} https://example.com", "x".repeat(MAX_LINE));
        assert_eq!(found(&mut links, 0, 0, &text), Vec::new());
    }

    #[test]
    fn a_path_is_asked_about_once_and_counts_when_the_file_is_there() {
        let mut links = Links::default();
        let path = PathLink {
            path: "src/main.rs".to_owned(),
            line: Some(1),
            column: None,
        };
        assert_eq!(links.lookup(&path), Lookup::Ask);
        assert_eq!(links.lookup(&path), Lookup::Pending, "asked already");
        links.answers.insert(path.path.clone(), Answer::Exists);
        assert_eq!(links.lookup(&path), Lookup::Known(true));
        links.answers.insert(path.path.clone(), Answer::Missing);
        assert_eq!(links.lookup(&path), Lookup::Known(false));
        links.forget();
        assert_eq!(
            links.lookup(&path),
            Lookup::Ask,
            "answers do not outlive Ctrl"
        );
    }

    #[test]
    fn the_pointer_is_on_a_link_only_over_its_own_text() {
        let spans = [(0, px(40.0), px(120.0)), (1, px(0.0), px(30.0))];
        assert!(on_spans(&spans, 0, px(40.0)));
        assert!(on_spans(&spans, 0, px(119.0)));
        assert!(!on_spans(&spans, 0, px(120.0)), "the end is outside");
        assert!(!on_spans(&spans, 0, px(10.0)));
        assert!(!on_spans(&spans, 2, px(50.0)), "another wrapped row");
        assert!(on_spans(&spans, 1, px(10.0)), "a link that wraps");
    }

    #[test]
    fn a_link_wins_only_on_a_plain_ctrl_click_on_its_text() {
        // left, secondary, single click, on a link
        assert!(follows_link(true, true, true, || true));
        // Off the link text the definition keeps the click.
        assert!(!follows_link(true, true, true, || false));
        // Without Ctrl the click is a click in the text, and nothing looks for a link.
        let mut looked = false;
        assert!(!follows_link(true, false, true, || {
            looked = true;
            true
        }));
        // A double click selects a word.
        assert!(!follows_link(true, true, false, || {
            looked = true;
            true
        }));
        // Other buttons never follow.
        assert!(!follows_link(false, true, true, || {
            looked = true;
            true
        }));
        assert!(!looked);
    }
}
