//! The peek over a hunk: what was committed and what is there now, one above the other, with the
//! commands for the change at the top.

use std::ops::Range;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::color;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, Div, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};

use crate::changes::{Hunk, hunk_at};
use crate::features::LineChangeKind;
use crate::geometry::count_f32;
use crate::view::{BAR_THICKNESS, EditorEvent, EditorView};
use vireo_ui::zoom::{scale, zoomed};

/// Lines of the body that show before it scrolls.
const MAX_BODY_LINES: usize = 12;
/// Lines of either side that are drawn; a hunk this long is read in the editor, not in a peek.
const MAX_SIDE_LINES: usize = 400;
/// Height of the row with the buttons.
const TOOLBAR_HEIGHT: f32 = 32.0;
/// Space between the peek and the text above or below it.
const GAP: f32 = 2.0;
/// Width of the column with the `-` and `+` signs.
const SIGN_WIDTH: f32 = 24.0;
/// How strongly removed and added lines are tinted.
const TINT: f32 = 0.14;

/// The peek over one hunk of a view.
pub(crate) struct Peek {
    /// The committed rows of the hunk it shows, which tell the hunk even as its rows move.
    base_rows: Range<u32>,
    /// The committed lines, as drawn.
    removed: Vec<SharedString>,
    scroll: ScrollHandle,
}

impl Peek {
    /// What the peek needs from a hunk of `base`, drawn with tabs `tab_width` wide.
    fn new(base: &str, hunk: &Hunk, tab_width: usize) -> Self {
        let skip = hunk.base_rows.start as usize;
        let take = hunk.base_rows.len().min(MAX_SIDE_LINES);
        Self {
            base_rows: hunk.base_rows.clone(),
            removed: base
                .split_inclusive('\n')
                .skip(skip)
                .take(take)
                .map(|line| shown(line, tab_width))
                .collect(),
            scroll: ScrollHandle::new(),
        }
    }
}

/// `line` as drawn: without its terminator, with tabs turned into spaces.
fn shown(line: &str, tab_width: usize) -> SharedString {
    let line = line.trim_end_matches(['\n', '\r']);
    if line.contains('\t') {
        line.replace('\t', &" ".repeat(tab_width.max(1))).into()
    } else {
        line.to_owned().into()
    }
}

/// How many lines a peek draws for a hunk that removes `removed` lines and adds `added`.
fn body_lines(removed: usize, added: usize) -> usize {
    removed.min(MAX_SIDE_LINES) + added.min(MAX_SIDE_LINES)
}

impl EditorView {
    /// The index of the hunk the open peek shows.
    pub(crate) fn peek_index(&self) -> Option<usize> {
        let peek = self.changes.peek.as_ref()?;
        self.changes
            .hunks
            .iter()
            .position(|hunk| hunk.base_rows == peek.base_rows)
    }

    /// Opens the peek over hunk `index`, or closes it when it is the one showing.
    pub(crate) fn toggle_peek(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.peek_index() == Some(index) {
            self.close_peek(cx);
        } else {
            self.open_peek(index, cx);
        }
    }

    pub(crate) fn open_peek(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(hunk) = self.changes.hunks.get(index) else {
            return;
        };
        let tab_width = self.editor().settings().tab_width;
        self.changes.peek = Some(Peek::new(&self.changes.base, hunk, tab_width));
        cx.notify();
    }

    pub(crate) fn close_peek(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = self.changes.peek.take().is_some();
        if was_open {
            cx.notify();
        }
        was_open
    }

    /// Opens the peek over the hunk at the cursor, or over the next one when the cursor is not
    /// in a hunk.
    pub(crate) fn show_hunk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.cursor_row();
        let Some(hunks) = self.current_hunks() else {
            return;
        };
        let index = hunk_at(hunks, row)
            .and_then(|hunk| hunks.iter().position(|other| other == hunk))
            .or_else(|| hunks.iter().position(|hunk| hunk.rows.start > row))
            .or_else(|| (!hunks.is_empty()).then_some(0));
        if let Some(index) = index {
            self.reveal_hunk(index, window, cx);
            self.open_peek(index, cx);
        }
    }

    /// Asks for the lines of `rows` to be staged.
    pub(crate) fn stage_rows(&mut self, rows: Vec<Range<u32>>, cx: &mut Context<Self>) {
        if rows.is_empty() {
            return;
        }
        cx.emit(EditorEvent::StageHunks {
            version: self.editor.buffer().version(),
            rows,
        });
    }

    /// The pixel height of a peek with `lines` lines in its body, border included.
    fn peek_height(&self, lines: usize) -> f32 {
        let line_height = self.layout.map_or(20.0, |layout| layout.line_height);
        scale(TOOLBAR_HEIGHT) + count_f32(lines.clamp(1, MAX_BODY_LINES)) * line_height + 2.0
    }

    /// Where the top of a peek of `height` pixels over `hunk` goes: under the last line of the
    /// hunk, above the first when it would not fit below, and against the bottom of the view when
    /// it fits neither way. `None` when the hunk is out of sight.
    fn peek_top(&self, hunk: &Hunk, height: f32) -> Option<f32> {
        let layout = self.layout?;
        let top_of = |row: u32| {
            count_f32(self.rows.start_of(row as usize)) * layout.line_height - self.scroll_top
        };
        let gap = scale(GAP);
        let below = top_of(hunk.rows.end) + gap;
        let above = top_of(hunk.rows.start) - gap - height;
        let room = layout.height();
        let top = if below + height <= room {
            below
        } else if above >= 0.0 {
            above
        } else {
            (room - height).max(0.0)
        };
        (top + height >= 0.0 && top <= room).then_some(top)
    }

    /// The peek over its hunk, if one is open and in sight.
    pub(crate) fn render_peek(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = self.peek_index()?;
        let layout = self.layout?;
        let style = self.style.as_ref()?;
        let (font_size, line_height) = (style.size, layout.line_height);
        let hunk = self.changes.hunks[index].clone();
        let buffer = self.editor.buffer();
        // The hunk may be a little older than the text, which could have lost the last lines.
        let last = (hunk.rows.end as usize).min(buffer.line_count());
        let added: Vec<SharedString> = (hunk.rows.start as usize..last)
            .take(MAX_SIDE_LINES)
            .map(|row| shown(&buffer.line(row).to_string(), style.tab_width))
            .collect();
        let peek = self.changes.peek.as_ref()?;
        let height = self.peek_height(body_lines(peek.removed.len(), added.len()));
        let top = self.peek_top(&hunk, height)?;
        let (removed, scroll) = (peek.removed.clone(), peek.scroll.clone());

        let tones = Tones::new(hunk.kind, cx);
        let theme = cx.theme().clone();
        let title = format!("Change {} of {}", index + 1, self.changes.hunks.len());
        let counts = format!("\u{2212}{}  +{}", hunk.base_rows.len(), hunk.rows.len());
        let toolbar = Self::peek_toolbar(title, counts, tones.kind, cx);
        let body = div()
            .id("hunk-peek-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .font_family(style.font.family.clone())
            .text_size(font_size)
            .child(side("\u{2212}", tones.removed, removed, line_height))
            .child(side("+", tones.added, added, line_height));

        Some(
            v_flex()
                .id("hunk-peek")
                // Hides the editor beneath from clicks, hovers and the wheel.
                .occlude()
                .absolute()
                .top(px(top))
                .left(px(layout.gutter))
                .right(px(BAR_THICKNESS + 2.0))
                .h(px(height))
                .overflow_hidden()
                .rounded(zoomed(6.0))
                .border_1()
                .border_color(tones.kind.opacity(0.55))
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .shadow_md()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(toolbar)
                .child(body)
                .into_any_element(),
        )
    }

    /// The row with what the peek shows and the buttons for the change.
    fn peek_toolbar(
        title: String,
        counts: String,
        kind: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        h_flex()
            .h(zoomed(TOOLBAR_HEIGHT))
            .flex_none()
            .px_2()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .size(zoomed(8.0))
                    .rounded_full()
                    .flex_none()
                    .mr_1()
                    .bg(kind),
            )
            .child(
                div()
                    .text_size(zoomed(12.5))
                    .text_color(theme.foreground)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .ml_2()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child(counts),
            )
            .child(peek_button(
                "peek-stage",
                IconName::Plus,
                ("Stage Change", "Ctrl+K Ctrl+Alt+S"),
                |this, _, cx| {
                    if let Some(hunk) = this.target_hunk() {
                        this.stage_rows(vec![hunk.rows], cx);
                    }
                },
                cx,
            ))
            .child(peek_button(
                "peek-revert",
                IconName::Undo2,
                ("Revert Change", "Ctrl+K Ctrl+Alt+R"),
                |this, window, cx| {
                    if let Some(hunk) = this.target_hunk() {
                        this.revert(&hunk, window, cx);
                    }
                },
                cx,
            ))
            .child(peek_button(
                "peek-previous",
                IconName::ChevronUp,
                ("Previous Change", "Shift+Alt+F5"),
                |this, window, cx| this.go_to_change(false, window, cx),
                cx,
            ))
            .child(peek_button(
                "peek-next",
                IconName::ChevronDown,
                ("Next Change", "Alt+F5"),
                |this, window, cx| this.go_to_change(true, window, cx),
                cx,
            ))
            .child(peek_button(
                "peek-close",
                IconName::X,
                ("Close", "Escape"),
                |this, _, cx| {
                    this.close_peek(cx);
                },
                cx,
            ))
    }
}

/// The colors of a peek: the border and dot by the kind of change, and the tints of the lines.
struct Tones {
    kind: Hsla,
    removed: Hsla,
    added: Hsla,
}

impl Tones {
    fn new(kind: LineChangeKind, cx: &Context<EditorView>) -> Self {
        let colors = &cx.vireo_theme().colors;
        let tone = |value| Hsla::from(color(value));
        let (removed, added) = (tone(colors.error), tone(colors.success));
        Self {
            kind: match kind {
                LineChangeKind::Added => added,
                LineChangeKind::Modified => tone(colors.accent),
                LineChangeKind::Deleted => removed,
            },
            removed,
            added,
        }
    }
}

/// `texts` as lines behind a `sign`, on a background of `tint`.
fn side(sign: &'static str, tint: Hsla, texts: Vec<SharedString>, line_height: f32) -> Div {
    v_flex().children(texts.into_iter().map(move |text| {
        h_flex()
            .h(px(line_height))
            .w_full()
            .bg(tint.opacity(TINT))
            .child(
                div()
                    .w(zoomed(SIGN_WIDTH))
                    .flex_none()
                    .text_center()
                    .text_color(tint)
                    .child(sign),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(text),
            )
    }))
}

/// A button of the toolbar that runs `action` on the view.
fn peek_button(
    id: &'static str,
    icon: IconName,
    (tooltip, keys): (&'static str, &'static str),
    action: impl Fn(&mut EditorView, &mut Window, &mut Context<EditorView>) + 'static,
    cx: &mut Context<EditorView>,
) -> IconButton {
    IconButton::new(id, icon)
        .size(FieldSize::Small)
        .tooltip(tooltip)
        .shortcut(keys)
        .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_shown_without_terminators_and_with_tabs_spaced_out() {
        assert_eq!(
            shown(
                "a	b
", 4
            ),
            "a    b"
        );
        assert_eq!(
            shown(
                "plain
", 4
            ),
            "plain"
        );
        assert_eq!(shown("no newline", 2), "no newline");
        assert_eq!(
            shown(
                "
", 4
            ),
            ""
        );
    }

    #[test]
    fn a_peek_keeps_the_committed_lines_of_its_hunk() {
        let hunk = Hunk {
            kind: LineChangeKind::Modified,
            rows: 1..2,
            base_rows: 1..3,
        };
        let peek = Peek::new(
            "a
	b
c
d
",
            &hunk,
            2,
        );
        assert_eq!(peek.removed, ["  b", "c"]);
        assert_eq!(peek.base_rows, 1..3);
    }

    #[test]
    fn long_hunks_are_cut_short() {
        assert_eq!(body_lines(3, 2), 5);
        assert_eq!(body_lines(MAX_SIDE_LINES + 50, 0), MAX_SIDE_LINES);
        assert_eq!(
            body_lines(MAX_SIDE_LINES * 2, MAX_SIDE_LINES * 2),
            MAX_SIDE_LINES * 2
        );
    }
}
