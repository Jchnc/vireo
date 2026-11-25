//! Find in the terminal: a bar over its top right corner, with the matches
//! drawn over the text.

use std::time::Duration;

use vireo_terminal::{SearchMatch, SearchQuery, Snapshot, Terminal};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::form::{FieldSize, IconButton, SearchField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, actions, div, px,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::TerminalPanel;
use vireo_ui::zoom::zoomed;

actions!(
    terminal_find,
    [
        OpenFind,
        CloseFind,
        FindNext,
        FindPrevious,
        ToggleCase,
        ToggleWord,
        ToggleRegex
    ]
);

const FIND_CONTEXT: &str = "TerminalFind";
const WIDTH: f32 = 420.0;
/// Quiet time after new output before the matches are looked up again.
const REFRESH_DELAY: Duration = Duration::from_millis(250);

pub(super) fn init(cx: &mut App) {
    let context = Some(FIND_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("escape", CloseFind, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            },
            OpenFind,
            context,
        ),
        KeyBinding::new("f3", FindNext, context),
        KeyBinding::new("shift-f3", FindPrevious, context),
        KeyBinding::new("alt-c", ToggleCase, context),
        KeyBinding::new("alt-w", ToggleWord, context),
        KeyBinding::new("alt-r", ToggleRegex, context),
    ]);
}

/// A search through the shown shell's output.
pub(super) struct FindBar {
    input: Entity<InputState>,
    query: SearchQuery,
    matches: Vec<SearchMatch>,
    current: Option<usize>,
    error: Option<String>,
    /// A new lookup is waiting for the output to settle.
    refresh_due: bool,
    _subscription: Subscription,
}

impl FindBar {
    /// "3 of 12", or what is wrong.
    fn summary(&self) -> SharedString {
        if let Some(error) = &self.error {
            return error.clone().into();
        }
        if self.query.text.is_empty() {
            return "".into();
        }
        match (self.current, self.matches.len()) {
            (_, 0) => "No results".into(),
            (Some(current), total) => format!("{} of {total}", current + 1).into(),
            (None, total) => format!("{total} found").into(),
        }
    }
}

/// The index of the match to start from: the first one at or below `top`,
/// else the last one above it.
fn first_from(matches: &[SearchMatch], top: usize) -> Option<usize> {
    let after = matches.partition_point(|found| found.row < top);
    if after < matches.len() {
        Some(after)
    } else {
        matches.len().checked_sub(1)
    }
}

/// The match to stay on when the list was rebuilt: the same one if it is
/// still there, else whatever now sits at its index.
fn keep(previous: Option<(usize, &SearchMatch)>, matches: &[SearchMatch]) -> Option<usize> {
    let (index, old) = previous?;
    matches
        .iter()
        .position(|found| found == old)
        .or_else(|| Some(index.min(matches.len().checked_sub(1)?)))
}

/// The match after (or before) `current`, wrapping around.
fn step(current: Option<usize>, total: usize, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match current {
        Some(current) if forward => (current + 1) % total,
        Some(current) => (current + total - 1) % total,
        None if forward => 0,
        None => total - 1,
    })
}

impl TerminalPanel {
    /// Handles the keys that belong to the find bar rather than the shell:
    /// the open key, and F3 to step once the bar is open.
    pub(super) fn find_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (mods, key) = (&event.keystroke.modifiers, event.keystroke.key.as_str());
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };
        if primary && !mods.shift && !mods.alt && key == "f" {
            self.open_find(window, cx);
            return true;
        }
        if key == "f3" && self.find.is_some() && !mods.control && !mods.alt && !mods.platform {
            self.step_match(!mods.shift, cx);
            return true;
        }
        false
    }

    /// Opens the bar, seeded with a short selection, and focuses its query.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seed = self
            .active_terminal()
            .and_then(Terminal::selected_text)
            .filter(|text| !text.is_empty() && !text.contains('\n') && text.len() <= 200);
        if self.find.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let subscription =
                cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => this.refresh_find(true, cx),
                    InputEvent::PressEnter { shift, .. } => this.step_match(!*shift, cx),
                    _ => {}
                });
            self.find = Some(FindBar {
                input,
                query: SearchQuery::default(),
                matches: Vec::new(),
                current: None,
                error: None,
                refresh_due: false,
                _subscription: subscription,
            });
        }
        let Some(bar) = &self.find else {
            return;
        };
        let input = bar.input.clone();
        input.update(cx, |state, cx| {
            if let Some(text) = &seed {
                state.set_value(text.clone(), window, cx);
            }
            state.select_all(window, cx);
        });
        window.focus(&input.focus_handle(cx), cx);
        self.refresh_find(true, cx);
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    /// Looks the matches up again after the query, an option or the output
    /// changed. With `follow`, the current match becomes the first one in
    /// view or after it, and is scrolled to.
    pub(super) fn refresh_find(&mut self, follow: bool, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.query.text = bar.input.read(cx).value().to_string();
        bar.refresh_due = false;
        let query = bar.query.clone();
        let found = match self.active_terminal() {
            Some(terminal) => terminal.search(&query).map_err(|err| err.to_string()),
            None => Ok(Vec::new()),
        };
        let top = self.active_terminal().map_or(0, Terminal::top_row);
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        match found {
            Ok(matches) => {
                bar.error = None;
                let previous = bar
                    .current
                    .and_then(|index| Some((index, bar.matches.get(index)?)));
                bar.current = if follow {
                    first_from(&matches, top)
                } else {
                    keep(previous, &matches)
                };
                bar.matches = matches;
            }
            Err(message) => {
                bar.error = Some(message);
                bar.matches.clear();
                bar.current = None;
            }
        }
        if follow {
            self.reveal_current();
        }
        cx.notify();
    }

    /// Looks the matches up once the output stops changing for a moment.
    pub(super) fn schedule_find_refresh(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        if bar.refresh_due || bar.query.text.is_empty() {
            return;
        }
        bar.refresh_due = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            let _ = this.update(cx, |this, cx| this.refresh_find(false, cx));
        })
        .detach();
    }

    /// Moves to the next or previous match and shows it.
    pub(super) fn step_match(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.current = step(bar.current, bar.matches.len(), forward);
        self.reveal_current();
        cx.notify();
    }

    fn reveal_current(&self) {
        let row = self
            .find
            .as_ref()
            .and_then(|bar| bar.matches.get(bar.current?))
            .map(|found| found.row);
        if let (Some(row), Some(terminal)) = (row, self.active_terminal()) {
            terminal.reveal_row(row);
        }
    }

    fn toggle_option(&mut self, change: impl FnOnce(&mut SearchQuery), cx: &mut Context<Self>) {
        if let Some(bar) = self.find.as_mut() {
            change(&mut bar.query);
            self.refresh_find(true, cx);
        }
    }

    /// The matches in view, drawn under the text; the current one is outlined.
    pub(super) fn find_highlights(&self, snapshot: &Snapshot, cx: &App) -> Vec<AnyElement> {
        let Some(bar) = &self.find else {
            return Vec::new();
        };
        let colors = &cx.vireo_theme().colors;
        let fill = Hsla::from(color(colors.accent)).opacity(0.22);
        let outline = color(colors.cursor);
        let top = snapshot
            .history_size
            .saturating_sub(snapshot.display_offset);
        let bottom = top + usize::from(snapshot.rows);
        let first = bar.matches.partition_point(|found| found.row < top);
        bar.matches
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, found)| found.row < bottom)
            .map(|(index, found)| {
                let cells = f32::from(found.cells.end - found.cells.start);
                let line = u16::try_from(found.row - top).unwrap_or(u16::MAX);
                div()
                    .absolute()
                    .left(px(f32::from(found.cells.start) * self.metrics.cell_width))
                    .top(px(f32::from(line) * self.metrics.line_height))
                    .w(zoomed(cells * self.metrics.cell_width))
                    .h(zoomed(self.metrics.line_height))
                    .rounded(zoomed(2.0))
                    .bg(fill)
                    .when(bar.current == Some(index), |el| {
                        el.border_1().border_color(outline)
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// The match case, whole word and regular expression switches.
    fn toggles(options: &SearchQuery, cx: &mut Context<Self>) -> [IconButton; 3] {
        [
            IconButton::new("terminal-find-case", IconName::CaseSensitive)
                .tooltip("Match Case")
                .shortcut("Alt+C")
                .toggled(options.case_sensitive)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_option(|q| q.case_sensitive = !q.case_sensitive, cx);
                })),
            IconButton::new("terminal-find-word", IconName::WholeWord)
                .tooltip("Match Whole Word")
                .shortcut("Alt+W")
                .toggled(options.whole_word)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_option(|q| q.whole_word = !q.whole_word, cx);
                })),
            IconButton::new("terminal-find-regex", IconName::Regex)
                .tooltip("Use Regular Expression")
                .shortcut("Alt+R")
                .toggled(options.regex)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_option(|q| q.regex = !q.regex, cx);
                })),
        ]
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.find.as_ref()?;
        let theme = cx.theme().clone();
        let failed = bar.error.is_some();
        let mut field = SearchField::new("terminal-find-field", &bar.input)
            .size(FieldSize::Small)
            .icon(false)
            .clearable(false)
            .invalid(failed);
        for toggle in Self::toggles(&bar.query, cx) {
            field = field.toggle(toggle);
        }
        Some(
            h_flex()
                .id("terminal-find")
                .key_context(FIND_CONTEXT)
                .on_action(cx.listener(|this, _: &CloseFind, window, cx| this.close_find(window, cx)))
                .on_action(cx.listener(|this, _: &OpenFind, window, cx| this.open_find(window, cx)))
                .on_action(cx.listener(|this, _: &FindNext, _, cx| this.step_match(true, cx)))
                .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.step_match(false, cx)))
                .on_action(cx.listener(|this, _: &ToggleCase, _, cx| {
                    this.toggle_option(|q| q.case_sensitive = !q.case_sensitive, cx);
                }))
                .on_action(cx.listener(|this, _: &ToggleWord, _, cx| {
                    this.toggle_option(|q| q.whole_word = !q.whole_word, cx);
                }))
                .on_action(cx.listener(|this, _: &ToggleRegex, _, cx| {
                    this.toggle_option(|q| q.regex = !q.regex, cx);
                }))
                // Clicks on the bar are not the terminal's.
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .absolute()
                .top(zoomed(6.0))
                .right(px(18.0))
                .w(zoomed(WIDTH))
                .p_1()
                .gap_1()
                .items_center()
                .rounded(zoomed(6.0))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_md()
                .text_size(zoomed(13.0))
                .child(field.flex_1())
                .child(
                    div()
                        .flex_none()
                        .w(zoomed(74.0))
                        .px_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(zoomed(12.0))
                        .text_color(if failed {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(bar.summary()),
                )
                .child(
                    IconButton::new("terminal-find-previous", IconName::ArrowUp)
                        .size(FieldSize::Small)
                        .tooltip("Previous Match")
                        .shortcut("Shift+Enter")
                        .on_click(cx.listener(|this, _, _, cx| this.step_match(false, cx))),
                )
                .child(
                    IconButton::new("terminal-find-next", IconName::ArrowDown)
                        .size(FieldSize::Small)
                        .tooltip("Next Match")
                        .shortcut("Enter")
                        .on_click(cx.listener(|this, _, _, cx| this.step_match(true, cx))),
                )
                .child(
                    IconButton::new("terminal-find-close", IconName::X)
                        .size(FieldSize::Small)
                        .tooltip("Close")
                        .shortcut("Escape")
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches_on(rows: &[usize]) -> Vec<SearchMatch> {
        rows.iter()
            .map(|&row| SearchMatch { row, cells: 0..1 })
            .collect()
    }

    #[test]
    fn the_first_match_in_view_or_below_starts() {
        let found = matches_on(&[2, 5, 5, 9]);

        assert_eq!(first_from(&found, 0), Some(0));
        assert_eq!(first_from(&found, 5), Some(1));
        assert_eq!(first_from(&found, 6), Some(3));
        // Nothing at or below: the closest one above.
        assert_eq!(first_from(&found, 10), Some(3));
        assert_eq!(first_from(&[], 0), None);
    }

    #[test]
    fn the_current_match_survives_a_rebuilt_list() {
        let old = matches_on(&[1, 4, 8]);
        let at = |index: usize| Some((index, &old[index]));

        // Output scrolled away the first line: the same match is found again.
        assert_eq!(keep(at(1), &matches_on(&[4, 8])), Some(0));
        // It is gone: the match now at its place, or the last one.
        assert_eq!(keep(at(1), &matches_on(&[1, 5, 8])), Some(1));
        assert_eq!(keep(at(2), &matches_on(&[1])), Some(0));
        assert_eq!(keep(at(0), &[]), None);
        assert_eq!(keep(None, &matches_on(&[1])), None);
    }

    #[test]
    fn stepping_wraps_around_both_ways() {
        assert_eq!(step(Some(0), 3, true), Some(1));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(1), 3, false), Some(0));
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(None, 0, true), None);
        assert_eq!(step(Some(0), 0, false), None);
    }
}
