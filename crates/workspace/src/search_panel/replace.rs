//! Replacing from the search panel: the replace field, previews on the
//! result lines and the requests the workspace carries out.

use std::ops::Range;
use std::path::{Path, PathBuf};

use vireo_search::{LineMatch, ReplaceError, Replacement};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{Icon, Sizable as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, Div, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PromptLevel, Stateful, StatefulInteractiveElement as _, StrikethroughStyle,
    Styled, StyledText, Window, div, px,
};

use super::{
    LineHit, SearchPanel, SearchPanelEvent, Status, plural, thousands, to_display, visible_start,
};

/// Group name of a result row, for the buttons that show on hover.
pub(super) const ROW_GROUP: &str = "search-row";
// Shown for a line break in a replacement, which cannot take a row of its own.
const LINE_BREAK: &str = "\u{21b5}";
// How many skipped files a report names before summing up the rest.
const LISTED_PROBLEMS: usize = 5;

/// What a replacement covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReplaceScope {
    /// Everything the search found.
    Everything,
    /// One file.
    File(PathBuf),
    /// One matching line of a file, by its 0-based number.
    Line(PathBuf, u32),
}

/// The lines the search found in one file, to replace in.
#[derive(Clone)]
pub(crate) struct ReplaceFile {
    pub path: PathBuf,
    pub lines: Vec<LineMatch>,
}

/// What the panel asks of the workspace: replace in these files. The
/// workspace reports back with [`SearchPanel::finish_replace`].
#[derive(Clone)]
pub(crate) struct ReplaceRequest {
    pub scope: ReplaceScope,
    pub replacement: Replacement,
    pub files: Vec<ReplaceFile>,
}

/// How a replacement went, file by file.
#[derive(Default)]
pub(crate) struct ReplaceReport {
    outcomes: Vec<(PathBuf, Result<usize, ReplaceError>)>,
}

impl ReplaceReport {
    pub(crate) fn push(&mut self, path: PathBuf, outcome: Result<usize, ReplaceError>) {
        self.outcomes.push((path, outcome));
    }

    pub(crate) fn extend(
        &mut self,
        outcomes: impl IntoIterator<Item = (PathBuf, Result<usize, ReplaceError>)>,
    ) {
        self.outcomes.extend(outcomes);
    }

    /// The number of replacements made and of the files they were made in.
    pub(crate) fn totals(&self) -> (usize, usize) {
        self.outcomes
            .iter()
            .filter_map(|(_, outcome)| outcome.as_ref().ok().copied().filter(|&n| n > 0))
            .fold((0, 0), |(count, files), n| (count + n, files + 1))
    }

    /// Whether `path` was handled without error.
    fn succeeded(&self, path: &Path) -> bool {
        self.outcomes
            .iter()
            .any(|(done, outcome)| done == path && outcome.is_ok())
    }

    /// How many files could not be replaced in.
    pub(crate) fn failures(&self) -> usize {
        self.outcomes.iter().filter(|(_, o)| o.is_err()).count()
    }

    /// A line per file that could not be replaced in, named by `name`, and a
    /// count of those left out.
    pub(crate) fn problems(&self, name: impl Fn(&Path) -> String) -> String {
        let mut lines: Vec<String> = self
            .outcomes
            .iter()
            .filter_map(|(path, outcome)| {
                let error = outcome.as_ref().err()?;
                Some(format!("{} {error}", name(path)))
            })
            .collect();
        if lines.len() > LISTED_PROBLEMS {
            let more = lines.len() - LISTED_PROBLEMS;
            lines.truncate(LISTED_PROBLEMS);
            lines.push(format!("and {more} more"));
        }
        lines.join("\n")
    }
}

/// "12 occurrences in 4 files".
pub(crate) fn describe(occurrences: usize, files: usize) -> String {
    format!(
        "{} {} in {} {}",
        thousands(occurrences),
        plural(occurrences, "occurrence", "occurrences"),
        thousands(files),
        plural(files, "file", "files"),
    )
}

impl ReplaceFile {
    pub(super) fn of(path: &Path, hits: &[LineHit]) -> Self {
        Self {
            path: path.to_path_buf(),
            lines: hits.iter().map(|hit| hit.found.clone()).collect(),
        }
    }
}

impl SearchPanel {
    /// Shows the replace field.
    pub(crate) fn reveal_replace(&mut self, cx: &mut Context<Self>) {
        self.show_replace = true;
        cx.notify();
    }

    pub(super) fn toggle_replace(&mut self, cx: &mut Context<Self>) {
        self.show_replace = !self.show_replace;
        cx.notify();
    }

    // Rebuilds what the previews are drawn from, after the replacement or
    // the search it belongs to changed. Nothing is previewed without text.
    pub(super) fn refresh_replacer(&mut self, cx: &mut Context<Self>) {
        let text = self.replacement.read(cx).value();
        self.replacer = self
            .searched
            .as_ref()
            .filter(|_| !text.is_empty())
            .and_then(|query| Replacement::new(query, &text).ok());
        cx.notify();
    }

    /// Whether there are finished results that can be replaced.
    pub(super) fn can_replace(&self) -> bool {
        !self.replacing && self.matches > 0 && matches!(self.status, Status::Done { .. })
    }

    // The matches the results list, which can be more than its lines.
    fn occurrences(&self) -> usize {
        self.files
            .iter()
            .flat_map(|file| &file.lines)
            .map(|hit| hit.found.ranges.len())
            .sum()
    }

    /// Replaces in everything found, once confirmed.
    pub(super) fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_replace() {
            return;
        }
        let what = format!(
            "Replace {}?",
            describe(self.occurrences(), self.files.len())
        );
        let limited = matches!(self.status, Status::Done { truncated: true });
        let detail = if limited {
            "Only the matches listed are replaced; the search stopped at its limit. Files that are open are edited in place, the others are rewritten on disk."
        } else {
            "Files that are open are edited in place and can be undone; the others are rewritten on disk."
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &what,
            Some(detail),
            &["Replace", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                let _ = this.update(cx, |this, cx| {
                    let files = this
                        .files
                        .iter()
                        .map(|file| ReplaceFile::of(&file.path, &file.lines))
                        .collect();
                    this.request_replace(ReplaceScope::Everything, files, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn replace_file(&mut self, file: usize, cx: &mut Context<Self>) {
        let Some(group) = self.files.get(file) else {
            return;
        };
        let scope = ReplaceScope::File(group.path.clone());
        let files = vec![ReplaceFile::of(&group.path, &group.lines)];
        self.request_replace(scope, files, cx);
    }

    pub(super) fn replace_line(&mut self, file: usize, line: usize, cx: &mut Context<Self>) {
        let Some(group) = self.files.get(file) else {
            return;
        };
        let Some(hit) = group.lines.get(line) else {
            return;
        };
        let scope = ReplaceScope::Line(group.path.clone(), hit.line);
        let files = vec![ReplaceFile::of(&group.path, std::slice::from_ref(hit))];
        self.request_replace(scope, files, cx);
    }

    // Hands the lines to the workspace, replacing them with the text typed
    // in the field and matching as the search that found them did.
    fn request_replace(
        &mut self,
        scope: ReplaceScope,
        files: Vec<ReplaceFile>,
        cx: &mut Context<Self>,
    ) {
        let Some(query) = self.searched.as_ref() else {
            return;
        };
        let text = self.replacement.read(cx).value();
        match Replacement::new(query, &text) {
            Ok(replacement) => {
                self.replacing = true;
                cx.emit(SearchPanelEvent::Replace(ReplaceRequest {
                    scope,
                    replacement,
                    files,
                }));
            }
            Err(error) => self.status = Status::Failed(error.to_string().into()),
        }
        cx.notify();
    }

    /// Takes the outcome of a request: replaced lines leave the results and
    /// a replacement of everything searches again.
    pub(crate) fn finish_replace(
        &mut self,
        scope: &ReplaceScope,
        report: &ReplaceReport,
        cx: &mut Context<Self>,
    ) {
        self.replacing = false;
        match scope {
            ReplaceScope::Everything => self.start(cx),
            ReplaceScope::File(path) if report.succeeded(path) => self.remove(path, None),
            ReplaceScope::Line(path, line) if report.succeeded(path) => {
                self.remove(path, Some(*line));
            }
            ReplaceScope::File(_) | ReplaceScope::Line(..) => {}
        }
        cx.notify();
    }

    // Drops a line, or without one a whole file, from the results.
    fn remove(&mut self, path: &Path, line: Option<u32>) {
        let Some(file) = self.files.iter().position(|file| file.path == path) else {
            return;
        };
        let group = &mut self.files[file];
        let before = group.occurrences();
        group
            .lines
            .retain(|hit| line.is_some_and(|only| hit.line != only));
        self.matches -= before - group.occurrences();
        if group.lines.is_empty() {
            self.files.remove(file);
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|(selected, number)| selected == path && line.is_none_or(|n| n == *number))
        {
            self.selected = None;
        }
        self.rebuild_rows();
    }

    // --- Rendering -------------------------------------------------------

    /// The chevron that shows and hides the replace field.
    pub(super) fn render_chevron(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let chevron = if self.show_replace {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let (hover, foreground) = (theme.list_hover, theme.foreground);
        div()
            .id("toggle-replace")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(16.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .text_color(theme.muted_foreground)
            .hover(move |style| style.bg(hover).text_color(foreground))
            .child(Icon::new(chevron).with_size(px(14.0)))
            .tooltip(vireo_ui::tooltip("Toggle Replace (Ctrl+Shift+H)"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_replace(cx)))
    }

    /// The button that replaces everything found, drawn inside the field.
    pub(super) fn render_replace_all(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let enabled = self.can_replace();
        let (hover, foreground) = (theme.list_hover, theme.foreground);
        div()
            .id("replace-all")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(22.0))
            .rounded(px(4.0))
            .text_color(theme.muted_foreground)
            .child(Icon::new(IconName::ReplaceAll).with_size(px(15.0)))
            .tooltip(vireo_ui::tooltip("Replace All (Ctrl+Alt+Enter)"))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(hover).text_color(foreground))
                    .on_click(cx.listener(|this, _, window, cx| this.replace_all(window, cx)))
            })
            .when(!enabled, |el| el.opacity(0.4))
    }

    /// A result line's text, with the replacement drawn after each match
    /// when there is one to preview.
    pub(super) fn line_text(&self, hit: &LineHit, theme: &Theme) -> StyledText {
        let preview = self
            .replacer
            .as_ref()
            .filter(|_| self.show_replace)
            .and_then(|replacement| preview(hit, replacement));
        if let Some(preview) = preview {
            let removed = HighlightStyle {
                color: Some(theme.muted_foreground),
                background_color: Some(theme.danger.opacity(0.18)),
                strikethrough: Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(theme.muted_foreground),
                }),
                ..HighlightStyle::default()
            };
            let added = HighlightStyle {
                color: Some(theme.foreground),
                font_weight: Some(FontWeight::SEMIBOLD),
                background_color: Some(theme.success.opacity(0.28)),
                ..HighlightStyle::default()
            };
            let mut highlights: Vec<_> = preview
                .removed
                .into_iter()
                .map(|range| (range, removed))
                .chain(preview.added.into_iter().map(|range| (range, added)))
                .collect();
            highlights.sort_by_key(|(range, _)| range.start);
            return StyledText::new(preview.text).with_highlights(highlights);
        }
        let highlight = HighlightStyle {
            color: Some(theme.foreground),
            font_weight: Some(FontWeight::SEMIBOLD),
            background_color: Some(theme.primary.opacity(0.3)),
            ..HighlightStyle::default()
        };
        StyledText::new(hit.text.clone())
            .with_highlights(hit.ranges.iter().map(|range| (range.clone(), highlight)))
    }
}

/// A small button for a result row.
pub(super) fn row_button(
    id: (&'static str, usize),
    icon: IconName,
    tip: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, foreground) = (theme.list_active, theme.foreground);
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .text_color(theme.muted_foreground)
        .hover(move |style| style.bg(hover).text_color(foreground))
        .child(Icon::new(icon).with_size(px(13.0)))
        .tooltip(vireo_ui::tooltip(tip))
}

/// Draws `button` over the right end of its row while the pointer is on it,
/// on `background` so the row's own text does not show through.
pub(super) fn hover_overlay(button: Stateful<Div>, background: Hsla) -> Div {
    h_flex()
        .absolute()
        .top_0()
        .right_0()
        .h_full()
        .px_1()
        .items_center()
        .bg(background)
        .invisible()
        .group_hover(ROW_GROUP, Styled::visible)
        .child(button)
}

/// What a result line looks like with its replacements drawn after the
/// matches they replace.
struct Preview {
    text: String,
    // The matches, and what replaces them, in `text`.
    removed: Vec<Range<usize>>,
    added: Vec<Range<usize>>,
}

/// `line` with each of `ranges` followed by its entry of `replacements`; a
/// range without one stays as it is.
fn splice(line: &str, ranges: &[Range<usize>], replacements: &[Option<String>]) -> Preview {
    let mut text = String::with_capacity(line.len());
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let mut done = 0;
    for (range, replacement) in ranges.iter().zip(replacements) {
        text.push_str(&line[done..range.start]);
        let Some(replacement) = replacement else {
            text.push_str(&line[range.clone()]);
            done = range.end;
            continue;
        };
        let start = text.len();
        text.push_str(&line[range.clone()]);
        removed.push(start..text.len());
        let start = text.len();
        text.push_str(&replacement.replace('\n', LINE_BREAK));
        if text.len() > start {
            added.push(start..text.len());
        }
        done = range.end;
    }
    text.push_str(&line[done..]);
    Preview {
        text,
        removed,
        added,
    }
}

/// The text to show for `hit` and the ranges of what is removed and added in
/// it, laid out like [`super::display_line`]. `None` when no match has a
/// replacement.
fn preview(hit: &LineHit, replacement: &Replacement) -> Option<Preview> {
    let found = &hit.found;
    let replacements = replacement.preview(&found.text, &found.ranges);
    if replacements.iter().all(Option::is_none) {
        return None;
    }
    let spliced = splice(&found.text, &found.ranges, &replacements);
    let (start, prefix) = visible_start(&spliced.text, spliced.removed.first().map(|r| r.start));
    let shown = |ranges: &[Range<usize>]| {
        ranges
            .iter()
            .filter_map(|range| to_display(range, start, prefix))
            .collect()
    };
    Some(Preview {
        text: format!("{prefix}{}", &spliced.text[start..]),
        removed: shown(&spliced.removed),
        added: shown(&spliced.added),
    })
}

#[cfg(test)]
mod tests {
    use vireo_search::SearchQuery;

    use super::*;

    fn query(text: &str) -> SearchQuery {
        SearchQuery {
            text: text.to_owned(),
            case_sensitive: false,
            whole_word: false,
            regex: false,
        }
    }

    fn hit(text: &str, ranges: Vec<Range<usize>>) -> LineHit {
        LineHit::new(LineMatch {
            line: 0,
            text: text.to_owned(),
            offset: 0,
            ranges,
        })
    }

    fn one(range: Range<usize>) -> Vec<Range<usize>> {
        std::iter::once(range).collect()
    }

    fn slices<'a>(text: &'a str, ranges: &[Range<usize>]) -> Vec<&'a str> {
        ranges.iter().map(|range| &text[range.clone()]).collect()
    }

    #[test]
    fn matches_are_followed_by_their_replacement() {
        let line = "let a = a + 1;";
        let replacements = vec![Some("count".to_owned()), Some("count".to_owned())];
        let preview = splice(line, &[4..5, 8..9], &replacements);
        assert_eq!(preview.text, "let acount = acount + 1;");
        assert_eq!(slices(&preview.text, &preview.removed), ["a", "a"]);
        assert_eq!(slices(&preview.text, &preview.added), ["count", "count"]);
    }

    #[test]
    fn a_match_without_replacement_is_left_alone() {
        let preview = splice("ab", &one(0..1), &[None]);
        assert_eq!(preview.text, "ab");
        assert_eq!(preview.removed, Vec::<Range<usize>>::new());
        assert_eq!(preview.added, Vec::<Range<usize>>::new());
    }

    #[test]
    fn deleting_marks_only_the_removed_text() {
        let preview = splice("a b", &one(0..1), &[Some(String::new())]);
        assert_eq!(preview.text, "a b");
        assert_eq!(slices(&preview.text, &preview.removed), ["a"]);
        assert_eq!(preview.added, Vec::<Range<usize>>::new());
    }

    #[test]
    fn line_breaks_in_a_replacement_stay_on_the_row() {
        let preview = splice("x", &one(0..1), &[Some("a\nb".to_owned())]);
        assert_eq!(preview.text, format!("xa{LINE_BREAK}b"));
        assert_eq!(
            slices(&preview.text, &preview.added),
            [format!("a{LINE_BREAK}b")]
        );
    }

    #[test]
    fn previews_expand_captures_and_follow_the_display() {
        let regex = SearchQuery {
            regex: true,
            ..query(r"(\w+)\(")
        };
        let replacement = Replacement::new(&regex, "call_$1(").expect("compiles");
        let text = "    run(1); go(2);";
        let line = hit(text, vec![4..8, 12..15]);
        let shown = preview(&line, &replacement).expect("previewed");
        assert_eq!(shown.text, "run(call_run(1); go(call_go(2);");
        assert_eq!(slices(&shown.text, &shown.removed), ["run(", "go("]);
        assert_eq!(slices(&shown.text, &shown.added), ["call_run(", "call_go("]);
    }

    #[test]
    fn nothing_is_previewed_when_nothing_matches_any_more() {
        let replacement = Replacement::new(&query("zzz"), "y").expect("compiles");
        assert!(preview(&hit("abc", one(0..3)), &replacement).is_none());
    }

    #[test]
    fn counts_are_described_in_words() {
        assert_eq!(describe(12, 4), "12 occurrences in 4 files");
        assert_eq!(describe(1, 1), "1 occurrence in 1 file");
        assert_eq!(describe(1_500, 2), "1,500 occurrences in 2 files");
    }

    #[test]
    fn a_report_counts_what_was_replaced() {
        let mut report = ReplaceReport::default();
        report.push(PathBuf::from("a"), Ok(3));
        report.push(PathBuf::from("b"), Ok(0));
        report.push(PathBuf::from("c"), Err(ReplaceError::Changed));
        report.push(PathBuf::from("d"), Ok(2));
        assert_eq!(report.totals(), (5, 2));
        assert_eq!(report.failures(), 1);
        assert!(report.succeeded(Path::new("b")));
        assert!(!report.succeeded(Path::new("c")));
        assert!(!report.succeeded(Path::new("missing")));
    }

    #[test]
    fn problems_name_each_file_and_cap_the_list() {
        let mut report = ReplaceReport::default();
        for name in ["a", "b", "c", "d", "e", "f", "g"] {
            report.push(PathBuf::from(name), Err(ReplaceError::Changed));
        }
        report.push(PathBuf::from("ok"), Ok(1));
        let text = report.problems(|path| path.display().to_string());
        assert_eq!(
            text,
            "a changed since the search\nb changed since the search\nc changed since the search\nd changed since the search\ne changed since the search\nand 2 more"
        );
    }
}
