//! Keeps a document's syntax tree current and answers highlight queries.
//!
//! Parsing runs in the background so neither opening a file nor typing in a
//! large one waits for it. Small documents reparse on the spot after an
//! edit, which costs a fraction of a millisecond and keeps colors exact.
//! While a background parse is pending, highlights come from the previous
//! tree and are shifted through the edits made since, so the text never
//! flashes uncolored.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ropey::Rope;
use vireo_editor_core::{Buffer, Editor, TextChange};
use vireo_language::{
    HighlightSpan, Language, LanguageRegistry, MAX_PARSE_BYTES, OutlineItem, Runnable, Syntax,
    Window, scan,
};
use vireo_ui::gpui::{App, AppContext as _, Context, Global, Task};

use crate::actions::Newline;
use crate::geometry::MAX_COLORED_BYTES;
use crate::view::EditorView;

/// The longest first line that is read to tell what language a file is.
const FIRST_LINE_BYTES: usize = 256;

// Up to this size an edit is reparsed synchronously, within a frame.
const SYNC_REPARSE_BYTES: usize = 128 * 1024;

// Documents larger than this are not read for their tests line by line.
const SCAN_LIMIT_BYTES: usize = 1024 * 1024;

/// Languages known to every editor in the application.
pub(crate) struct Languages(pub Arc<LanguageRegistry>);

impl Global for Languages {}

pub(crate) fn init(cx: &mut App) {
    cx.set_global(Languages(Arc::new(LanguageRegistry::new())));
}

/// The languages every editor can use, for pickers and previews.
pub fn languages(cx: &App) -> Arc<LanguageRegistry> {
    Arc::clone(&cx.global::<Languages>().0)
}

#[derive(Clone)]
struct Parsed {
    syntax: Syntax,
    /// The text `syntax` was parsed from; node text and query predicates
    /// read it, so it must match the tree rather than the current buffer.
    rope: Rope,
    version: u64,
}

/// Where a tree that was installed differs from the one it replaced.
struct Installed {
    /// The generation the tree was given.
    generation: u64,
    /// The version of the text it was parsed from.
    version: u64,
    /// Byte ranges of that text, or `None` when they are not known.
    changed: Option<Vec<Range<usize>>>,
}

/// How many stretches of a text too large to parse are kept: the one on screen, and those
/// the minimap and a jump away asked for.
const WINDOWS: usize = 3;

/// How many installed trees are remembered, which is as far back as a view can
/// have drawn a frame before they replaced one another.
const REMEMBERED_TREES: usize = 8;

#[derive(Default)]
pub(crate) struct SyntaxState {
    language: Option<Arc<Language>>,
    /// Whether a person chose the language, which no later detection takes away.
    picked: bool,
    parsed: Option<Parsed>,
    /// Bumped whenever the parse result changes, so shaped lines are redone.
    generation: u64,
    /// What each of the latest trees changed, to redo only the lines it did.
    installed: VecDeque<Installed>,
    cancel: Arc<AtomicBool>,
    task: Option<Task<()>>,
    /// The version of the text whose tests were found by reading its lines,
    /// for a document of a language that has no grammar.
    scanned_at: Option<u64>,
    /// The stretches of a text over [`MAX_PARSE_BYTES`] that were parsed to color what is looked
    /// at, with the version of the text they were cut from.
    windows: RefCell<Vec<(u64, Window)>>,
}

impl SyntaxState {
    pub(crate) fn language(&self) -> Option<&Arc<Language>> {
        self.language.as_ref()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Takes note that the tree just installed changed `syntax`'s ranges.
    fn remember(&mut self, syntax: &Syntax, version: u64) {
        if self.installed.len() == REMEMBERED_TREES {
            self.installed.pop_front();
        }
        self.installed.push_back(Installed {
            generation: self.generation,
            version,
            changed: syntax.changed_ranges().map(<[_]>::to_vec),
        });
    }

    /// The lines of the current text whose colors may differ from what they
    /// were at generation `since`, or `None` when that is not known and every
    /// line must be taken as changed.
    pub(crate) fn changed_lines(&self, since: u64, buffer: &Buffer) -> Option<Vec<Range<usize>>> {
        let trees: Vec<&Installed> = self
            .installed
            .iter()
            .filter(|tree| tree.generation > since)
            .collect();
        // A tree that was not installed in between, such as a new language,
        // leaves a gap.
        let wanted = usize::try_from(self.generation.checked_sub(since)?).ok()?;
        if trees.len() != wanted
            || trees
                .first()
                .is_some_and(|tree| tree.generation != since + 1)
        {
            return None;
        }
        let rope = buffer.rope();
        let last = rope.len_bytes();
        let mut lines = Vec::new();
        for tree in trees {
            // The text the tree was parsed from may be behind the buffer.
            let edits = if tree.version == buffer.version() {
                None
            } else {
                Some(buffer.changes_since(tree.version)?)
            };
            for range in tree.changed.as_ref()? {
                let (start, end) = edits.as_ref().map_or((range.start, range.end), |changes| {
                    (
                        map_forward(range.start, changes),
                        map_forward(range.end, changes),
                    )
                });
                // An empty range stands for a change at its start.
                lines
                    .push(rope.byte_to_line(start.min(last))..rope.byte_to_line(end.min(last)) + 1);
            }
        }
        Some(lines)
    }

    /// Highlights for `range` of the current text. A tree that lags behind
    /// the buffer is used through the edits since; when those are unknown
    /// there are no highlights rather than misplaced ones.
    pub(crate) fn highlights(&self, buffer: &Buffer, range: Range<usize>) -> Vec<HighlightSpan> {
        let Some(parsed) = &self.parsed else {
            return self.windowed_highlights(buffer, range);
        };
        if parsed.version == buffer.version() {
            return parsed.syntax.highlights(buffer.rope(), range);
        }
        let Some(changes) = buffer.changes_since(parsed.version) else {
            return Vec::new();
        };
        let old_range = map_back(range.start, &changes)..map_back(range.end, &changes);
        parsed
            .syntax
            .highlights(&parsed.rope, old_range)
            .into_iter()
            .filter_map(|span| {
                let start = map_forward(span.range.start, &changes).max(range.start);
                let end = map_forward(span.range.end, &changes).min(range.end);
                (start < end).then_some(HighlightSpan {
                    range: start..end,
                    ..span
                })
            })
            .collect()
    }

    /// Highlights for `range` of a text too large to have a tree: from a stretch of it around
    /// `range`, which is parsed when none that is current holds it, and again after an edit.
    fn windowed_highlights(&self, buffer: &Buffer, range: Range<usize>) -> Vec<HighlightSpan> {
        let Some(language) = &self.language else {
            return Vec::new();
        };
        if buffer.len() <= MAX_PARSE_BYTES {
            return Vec::new();
        }
        let mut windows = self.windows.borrow_mut();
        windows.retain(|(version, _)| *version == buffer.version());
        let held = windows.iter().position(|(_, window)| window.covers(&range));
        let at = if let Some(at) = held {
            at
        } else {
            let Some(window) = Window::around(Arc::clone(language), buffer.rope(), &range) else {
                return Vec::new();
            };
            if windows.len() == WINDOWS {
                windows.remove(0);
            }
            windows.push((buffer.version(), window));
            windows.len() - 1
        };
        windows[at].1.highlights(&range)
    }

    /// The current tree with the text and buffer version it was parsed from.
    pub(crate) fn snapshot(&self) -> Option<(Syntax, Rope, u64)> {
        let parsed = self.parsed.as_ref()?;
        Some((parsed.syntax.clone(), parsed.rope.clone(), parsed.version))
    }

    /// Whether the document has a language whose tree is yet to arrive.
    pub(crate) fn parsing(&self) -> bool {
        self.language.is_some() && self.parsed.is_none() && self.task.is_some()
    }

    fn cancel_pending(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.task = None;
    }
}

/// Frees a tree that nothing uses any more off the UI thread: that of a large
/// file takes tens of milliseconds to free, which a frame cannot spare each
/// time the tree is replaced after a keystroke.
fn retire(old: Option<Parsed>, cx: &mut App) {
    if let Some(old) = old {
        cx.background_spawn(async move { drop(old) }).detach();
    }
}

/// Where the highlights of the line at `start..end` stop: a line is colored
/// only up to [`MAX_COLORED_BYTES`] characters, and asking for the colors of
/// the rest of a minified file's one line would cost more than the whole
/// frame.
pub(crate) fn colored_end(rope: &Rope, start: usize, end: usize) -> usize {
    let first = rope.byte_to_char(start);
    let stop = (first + MAX_COLORED_BYTES).min(rope.len_chars());
    rope.char_to_byte(stop).min(end)
}

/// What to ask for the highlights of `lines`, as the lines and the byte range
/// of each question: the ordinary lines in one, and a long line, which gets
/// one of its own, only as far as it is colored.
pub(crate) fn highlight_batches(
    rope: &Rope,
    lines: Range<usize>,
) -> Vec<(Range<usize>, Range<usize>)> {
    let mut batches: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    let mut ordinary = false;
    for line in lines {
        let start = rope.line_to_byte(line);
        let end = rope.line_to_byte(line + 1);
        if end - start > MAX_COLORED_BYTES {
            batches.push((line..line + 1, start..colored_end(rope, start, end)));
            ordinary = false;
        } else if let (true, Some((rows, bytes))) = (ordinary, batches.last_mut()) {
            rows.end = line + 1;
            bytes.end = end;
        } else {
            batches.push((line..line + 1, start..end));
            ordinary = true;
        }
    }
    batches
}

/// Where an offset of the old text ends up in the new one. Offsets inside
/// replaced text collapse to the start of the replacement.
pub(crate) fn map_forward(mut offset: usize, changes: &[TextChange]) -> usize {
    for change in changes {
        if offset >= change.old_end {
            offset = offset - change.old_end + change.new_end;
        } else if offset > change.start {
            offset = change.start;
        }
    }
    offset
}

/// Inverse of [`map_forward`], for turning a range of the new text into the
/// range of the old text to query.
fn map_back(mut offset: usize, changes: &[TextChange]) -> usize {
    for change in changes.iter().rev() {
        if offset >= change.new_end {
            offset = offset - change.new_end + change.old_end;
        } else if offset > change.start {
            offset = change.start;
        }
    }
    offset
}

impl EditorView {
    /// Picks the language from the file name, or from the first line for
    /// files without a telling name, and parses the document with it.
    pub(crate) fn detect_language(&mut self, path: Option<&Path>, cx: &mut Context<Self>) {
        let language = path.and_then(|path| self.language_of(path, cx));
        self.syntax.picked = false;
        self.set_language(language, cx);
    }

    /// Sets the language a person chose, `None` for plain text. It stays when the languages of
    /// extensions are loaded again, as far as the language still exists.
    pub fn pick_language(&mut self, language: Option<Arc<Language>>, cx: &mut Context<Self>) {
        self.set_language(language, cx);
        self.syntax.picked = true;
        self.tell_peers(cx, |peer, _| peer.syntax.picked = true);
    }

    /// The language the registry gives the file at `path`, going by its name and by the start
    /// of the text.
    fn language_of(&self, path: &Path, cx: &App) -> Option<Arc<Language>> {
        let buffer = self.editor.buffer();
        // Only the start of the line is read: a minified file is one line of megabytes.
        let first_line = (buffer.line_count() > 0).then(|| {
            let line = buffer.rope().line(0);
            let end = line.len_bytes().min(FIRST_LINE_BYTES);
            let end = line.char_to_byte(line.byte_to_char(end));
            line.byte_slice(..end).to_string()
        });
        cx.global::<Languages>()
            .0
            .for_path(path, first_line.as_deref())
    }

    /// Takes the language the registry has now for the document, after the languages of extensions
    /// changed: the one of the same name, or else the one the file's name gives. A language a
    /// person picked, plain text included, is kept for as long as it exists. Parses again only
    /// when it is not the value already held, and says whether it was.
    pub fn refresh_language(&mut self, cx: &mut Context<Self>) -> bool {
        let named = self
            .syntax
            .language
            .as_ref()
            .and_then(|held| cx.global::<Languages>().0.by_name(held.name()));
        if self.syntax.picked && named.is_none() {
            if self.syntax.language.is_none() {
                return false;
            }
            // The language is gone: the file is detected anew.
            self.syntax.picked = false;
        }
        let wanted = named.or_else(|| {
            let path = self.path.clone()?;
            self.language_of(&path, cx)
        });
        let same = match (&wanted, &self.syntax.language) {
            (Some(wanted), Some(held)) => Arc::ptr_eq(wanted, held),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let picked = self.syntax.picked;
            self.set_language(wanted, cx);
            self.syntax.picked = picked;
        }
        !same
    }

    /// Sets the language and parses the whole document anew.
    pub fn set_language(&mut self, language: Option<Arc<Language>>, cx: &mut Context<Self>) {
        self.forget_syntax(language.clone());
        self.parse_in_background(None, cx);
        self.schedule_fold_ranges(cx);
        // The view that leads parses, which may be another one than this.
        self.tell_peers(cx, move |peer, cx| {
            peer.forget_syntax(language.clone());
            peer.parse_in_background(None, cx);
            peer.schedule_fold_ranges(cx);
            cx.notify();
        });
        cx.notify();
    }

    /// Takes `language`, whose tree is yet to come.
    fn forget_syntax(&mut self, language: Option<Arc<Language>>) {
        self.editor.settings_mut().typing = language
            .as_deref()
            .and_then(Language::typing)
            .cloned()
            .unwrap_or_default();
        let state = &mut self.syntax;
        state.cancel_pending();
        state.language = language;
        state.parsed = None;
        state.scanned_at = None;
        state.generation += 1;
        state.installed.clear();
        state.windows.get_mut().clear();
        self.set_runnables(Vec::new(), 0);
    }

    /// Takes the language and tree another view of the document has.
    pub(crate) fn adopt_syntax(
        &mut self,
        language: Option<Arc<Language>>,
        parsed: Option<(Syntax, Rope, u64)>,
    ) {
        self.forget_syntax(language);
        if let Some((syntax, rope, version)) = parsed {
            self.syntax.parsed = Some(Parsed {
                syntax,
                rope,
                version,
            });
        }
    }

    /// The document's language, if it has one.
    pub fn language(&self) -> Option<&Arc<Language>> {
        self.syntax.language()
    }

    /// The items of the file that the language's outline query selects, in file
    /// order and with their nesting; empty while the tree is yet to come or when
    /// the language has no such query. The items are those of the text the tree was
    /// parsed from, the second value.
    pub fn outline_items(&self) -> Option<(Vec<OutlineItem>, Rope)> {
        let (syntax, rope, _) = self.syntax.snapshot()?;
        syntax
            .language()
            .has_outline()
            .then(|| (syntax.outline(&rope), rope))
    }

    /// Breaks the lines at the cursors. A language with an indent query says how
    /// deep the new lines are, from the tree of the text as it is; without one,
    /// or while the tree is behind the text, they are indented from the line
    /// above.
    pub(crate) fn newline(
        &mut self,
        _: &Newline,
        window: &mut vireo_ui::gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let tab_width = self.editor.settings().tab_width;
        let version = self.editor.buffer().version();
        let current = self
            .syntax
            .snapshot()
            .filter(|(syntax, _, parsed)| *parsed == version && syntax.language().has_indents());
        match current {
            Some((syntax, rope, _)) => self.apply(window, cx, |editor: &mut Editor| {
                editor.newline_with(|offset| syntax.indent_column(&rope, offset, tab_width));
            }),
            None => self.apply(window, cx, Editor::newline),
        }
    }

    /// Brings the tree up to date with the buffer. Cheap when it already is.
    pub(crate) fn reparse(&mut self, cx: &mut Context<Self>) {
        if !self.leads() {
            return;
        }
        let Some(language) = self.syntax.language.clone() else {
            self.scan_runnables(cx);
            return;
        };
        // A parse in flight picks up newer edits when it lands; restarting
        // it on every keystroke could starve a large file of colors.
        if self.syntax.task.is_some() {
            return;
        }
        let buffer = self.editor.buffer();
        let Some(parsed) = &self.syntax.parsed else {
            return;
        };
        if parsed.version == buffer.version() {
            return;
        }
        let previous = buffer
            .changes_since(parsed.version)
            .map(|changes| (parsed.syntax.clone(), changes));
        if let Some((syntax, changes)) = &previous
            && buffer.len() <= SYNC_REPARSE_BYTES
        {
            let rope = buffer.rope().clone();
            let version = buffer.version();
            drop(buffer);
            if let Some(syntax) = Syntax::parse(
                language,
                &rope,
                Some((syntax, changes)),
                &AtomicBool::new(false),
            ) {
                let runnables = self.wanted_runnables(&syntax, &rope);
                self.install(syntax, rope, (version, runnables), cx);
            }
            return;
        }
        drop(buffer);
        self.parse_in_background(previous, cx);
    }

    /// The programs and tests of a text just parsed, when run buttons show.
    fn wanted_runnables(&self, syntax: &Syntax, rope: &Rope) -> Vec<Runnable> {
        if self.appearance.run_buttons {
            syntax.runnables(rope)
        } else {
            Vec::new()
        }
    }

    /// The language the file's programs and tests are of: the one it is
    /// parsed as, or one whose tests are found by reading its lines.
    pub fn run_language(&self) -> Option<&str> {
        self.language()
            .map(|language| language.name())
            .or_else(|| self.path.as_deref().and_then(scan::language_of))
    }

    /// Finds the tests of a file whose language has no grammar, by reading
    /// its lines, when the text is not the one they were found in.
    fn scan_runnables(&mut self, cx: &mut Context<Self>) {
        let Some(language) = self.path.as_deref().and_then(scan::language_of) else {
            return;
        };
        let buffer = self.editor.buffer();
        let version = buffer.version();
        if self.syntax.scanned_at == Some(version) {
            return;
        }
        let items = if self.appearance.run_buttons && buffer.len() <= SCAN_LIMIT_BYTES {
            scan::find(language, &buffer.rope().to_string())
        } else {
            Vec::new()
        };
        drop(buffer);
        self.syntax.scanned_at = Some(version);
        self.tell_peers(cx, {
            let items = items.clone();
            move |peer, cx| {
                peer.syntax.scanned_at = Some(version);
                peer.set_runnables(items.clone(), version);
                cx.notify();
            }
        });
        self.set_runnables(items, version);
        cx.notify();
    }

    /// Works the run buttons out again from the tree, as when they were
    /// switched on.
    pub(crate) fn refresh_runnables(&mut self) {
        let Some((syntax, rope, version)) = self.syntax.snapshot() else {
            // A file without a tree is read again by its lines.
            self.syntax.scanned_at = None;
            return;
        };
        let runnables = self.wanted_runnables(&syntax, &rope);
        self.set_runnables(runnables, version);
    }

    fn install(
        &mut self,
        syntax: Syntax,
        rope: Rope,
        (version, runnables): (u64, Vec<Runnable>),
        cx: &mut Context<Self>,
    ) {
        self.tell_peers(cx, {
            let (syntax, rope, runnables) = (syntax.clone(), rope.clone(), runnables.clone());
            move |peer, cx| {
                peer.set_runnables(runnables.clone(), version);
                let old = peer.syntax.parsed.replace(Parsed {
                    syntax: syntax.clone(),
                    rope: rope.clone(),
                    version,
                });
                retire(old, cx);
                peer.syntax.generation += 1;
                peer.syntax.remember(&syntax, version);
                cx.notify();
            }
        });
        self.set_runnables(runnables, version);
        let state = &mut self.syntax;
        state.generation += 1;
        state.remember(&syntax, version);
        let old = state.parsed.replace(Parsed {
            syntax,
            rope,
            version,
        });
        retire(old, cx);
        self.schedule_fold_ranges(cx);
    }

    fn parse_in_background(
        &mut self,
        previous: Option<(Syntax, Vec<TextChange>)>,
        cx: &mut Context<Self>,
    ) {
        if !self.leads() {
            return;
        }
        let Some(language) = self.syntax.language.clone() else {
            return;
        };
        let buffer = self.editor.buffer();
        let rope = buffer.rope().clone();
        let version = buffer.version();
        drop(buffer);
        let cancel = Arc::clone(&self.syntax.cancel);
        let with_runnables = self.appearance.run_buttons;
        let parse = cx.background_spawn(async move {
            // Compiling the queries here keeps that cost off the first frame.
            if let Err(err) = language.warm_up() {
                tracing::warn!("{err}");
            }
            let previous = previous
                .as_ref()
                .map(|(syntax, changes)| (syntax, changes.as_slice()));
            let syntax = Syntax::parse(language, &rope, previous, &cancel);
            syntax.map(|syntax| {
                let runnables = if with_runnables {
                    syntax.runnables(&rope)
                } else {
                    Vec::new()
                };
                (syntax, rope, runnables)
            })
        });
        self.syntax.task = Some(cx.spawn(async move |this, cx| {
            let parsed = parse.await;
            let _ = this.update(cx, |this, cx| {
                this.syntax.task = None;
                if let Some((syntax, rope, runnables)) = parsed {
                    this.install(syntax, rope, (version, runnables), cx);
                    cx.notify();
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use vireo_editor_core::{Edit, Point};
    use vireo_language::{Highlight, LanguageRegistry};

    use super::*;

    fn change(start: usize, old_end: usize, new_end: usize) -> TextChange {
        TextChange {
            start,
            old_end,
            new_end,
            start_point: Point::default(),
            old_end_point: Point::default(),
            new_end_point: Point::default(),
        }
    }

    /// Forty small Rust items, the 21st of which has `let x = 20;` on line 61.
    fn forty_items() -> String {
        let mut text = String::new();
        for n in 0..40 {
            writeln!(text, "fn f{n}() {{\n    let x = {n};\n}}").expect("a string takes it");
        }
        text
    }

    fn rust(text: &str) -> (Buffer, Syntax) {
        let buffer = Buffer::new(text);
        let language = LanguageRegistry::new().by_name("rust").expect("bundled");
        let syntax =
            Syntax::parse(language, buffer.rope(), None, &AtomicBool::new(false)).expect("parsed");
        (buffer, syntax)
    }

    /// Installs the parse of `buffer` after `since` as `state` would, as generation `generation`.
    fn install_after(
        state: &mut SyntaxState,
        buffer: &Buffer,
        since: &Syntax,
        version: u64,
        generation: u64,
    ) {
        let changes = buffer.changes_since(version).expect("logged");
        let language = LanguageRegistry::new().by_name("rust").expect("bundled");
        let syntax = Syntax::parse(
            language,
            buffer.rope(),
            Some((since, &changes)),
            &AtomicBool::new(false),
        )
        .expect("parsed");
        state.generation = generation;
        state.remember(&syntax, buffer.version());
        state.parsed = Some(Parsed {
            syntax,
            rope: buffer.rope().clone(),
            version: buffer.version(),
        });
    }

    #[test]
    fn a_reparse_after_a_character_changes_the_colors_of_the_line_it_was_typed_in() {
        let text = forty_items();
        let (mut buffer, first) = rust(&text);
        let mut state = SyntaxState::default();
        let version = buffer.version();
        // `let x = 20;` is line 61.
        let at = text.find("let x = 20").expect("there") + 5;
        buffer
            .edit([Edit {
                range: at..at,
                text: "s".to_owned(),
            }])
            .expect("valid");
        install_after(&mut state, &buffer, &first, version, 1);

        let lines = state
            .changed_lines(0, &buffer)
            .expect("an incremental parse knows");
        assert_ne!(lines.len(), 0);
        assert!(
            lines.iter().any(|stretch| stretch.contains(&61)),
            "{lines:?}"
        );
        assert!(
            lines.iter().all(|stretch| stretch.len() <= 4),
            "{lines:?} is more than the item that was edited"
        );
        // Nothing is asked of a tree that is the one that was seen.
        assert_eq!(state.changed_lines(1, &buffer), Some(Vec::new()));
    }

    #[test]
    fn what_a_tree_changed_is_followed_through_the_edits_made_since_it_was_parsed() {
        let text = forty_items();
        let (mut buffer, first) = rust(&text);
        let mut state = SyntaxState::default();
        let version = buffer.version();
        let at = text.find("let x = 20").expect("there") + 5;
        buffer
            .edit([Edit {
                range: at..at,
                text: "s".to_owned(),
            }])
            .expect("valid");
        install_after(&mut state, &buffer, &first, version, 1);
        // Two lines are put above it before the view looks.
        buffer
            .edit([Edit {
                range: 0..0,
                text: "// one\n// two\n".to_owned(),
            }])
            .expect("valid");
        let lines = state.changed_lines(0, &buffer).expect("known");
        assert!(
            lines.iter().any(|stretch| stretch.contains(&63)),
            "{lines:?}"
        );
        assert!(
            lines.iter().all(|stretch| !stretch.contains(&61)),
            "{lines:?}"
        );
    }

    #[test]
    fn a_tree_without_its_history_leaves_every_line_open_to_change() {
        let (buffer, syntax) = rust("fn main() {}\n");
        let mut state = SyntaxState {
            generation: 1,
            ..SyntaxState::default()
        };
        // A first parse does not know what it replaced.
        state.remember(&syntax, buffer.version());
        assert_eq!(state.changed_lines(0, &buffer), None);
        // Nor does a generation that was not installed through the state.
        state.generation = 3;
        assert_eq!(state.changed_lines(1, &buffer), None);
    }

    #[test]
    fn a_long_line_is_highlighted_only_as_far_as_it_is_colored() {
        let long = "a".repeat(MAX_COLORED_BYTES * 3);
        let rope = Rope::from_str(&format!("one\ntwo\n{long}\nlast\n"));
        let long_start = 8;
        let long_end = long_start + long.len() + 1;
        assert_eq!(
            highlight_batches(&rope, 0..4),
            [
                (0..2, 0..long_start),
                (2..3, long_start..long_start + MAX_COLORED_BYTES),
                (3..4, long_end..rope.len_bytes()),
            ]
        );
        // Without the long line the lines are one question.
        assert_eq!(highlight_batches(&rope, 0..2), [(0..2, 0..long_start)]);
        assert_eq!(
            highlight_batches(&rope, 3..4),
            [(3..4, long_end..rope.len_bytes())]
        );
    }

    #[test]
    fn the_cut_of_a_long_line_falls_on_a_character() {
        // Two bytes to a character: the cut is MAX_COLORED_BYTES characters in.
        let rope = Rope::from_str(&"é".repeat(MAX_COLORED_BYTES * 2));
        let end = colored_end(&rope, 0, rope.len_bytes());
        assert_eq!(end, MAX_COLORED_BYTES * 2);
        assert_eq!(rope.char_to_byte(rope.byte_to_char(end)), end);
        // A line that is shorter keeps its own end.
        assert_eq!(colored_end(&rope, 0, 10), 10);
    }

    #[test]
    fn offsets_shift_past_edits_and_collapse_inside_them() {
        // "abcdef": "cd" replaced by "XYZ" gives "abXYZef".
        let changes = [change(2, 4, 5)];
        assert_eq!(map_forward(1, &changes), 1);
        assert_eq!(map_forward(3, &changes), 2);
        assert_eq!(map_forward(4, &changes), 5);
        assert_eq!(map_forward(6, &changes), 7);
        assert_eq!(map_back(7, &changes), 6);
        assert_eq!(map_back(3, &changes), 2);
        assert_eq!(map_back(1, &changes), 1);
    }

    #[test]
    fn stale_tree_highlights_follow_the_text() {
        let registry = LanguageRegistry::new();
        let rust = registry.by_name("Rust").expect("bundled");
        let mut buffer = Buffer::default();
        buffer
            .edit([Edit {
                range: 0..0,
                text: "fn main() {}\n".to_owned(),
            }])
            .expect("valid");
        let rope = buffer.rope().clone();
        let syntax = Syntax::parse(rust, &rope, None, &AtomicBool::new(false)).expect("parsed");
        let state = SyntaxState {
            parsed: Some(Parsed {
                syntax,
                rope,
                version: buffer.version(),
            }),
            ..SyntaxState::default()
        };
        let keyword = |state: &SyntaxState, buffer: &Buffer| {
            state
                .highlights(buffer, 0..buffer.len())
                .into_iter()
                .find(|span| span.highlight == Highlight::Keyword)
                .map(|span| span.range)
        };
        assert_eq!(keyword(&state, &buffer), Some(0..2));

        buffer
            .edit([Edit {
                range: 0..0,
                text: "pub ".to_owned(),
            }])
            .expect("valid");
        // The old tree has not seen `pub`, but `fn` keeps its color where
        // it moved to.
        let spans = state.highlights(&buffer, 0..buffer.len());
        assert!(
            spans
                .iter()
                .any(|span| span.range == (4..6) && span.highlight == Highlight::Keyword),
            "{spans:?}"
        );
    }

    /// A Rust file over the size that is parsed.
    fn large_rust() -> Buffer {
        let mut text = String::new();
        let mut number = 0;
        while text.len() <= MAX_PARSE_BYTES + 1024 {
            writeln!(
                text,
                "pub fn f{number}() {{
    let x = {number};
}}"
            )
            .expect("a string takes it");
            number += 1;
        }
        Buffer::new(&text)
    }

    #[test]
    fn a_text_too_large_to_parse_is_colored_where_it_is_looked_at() {
        let mut buffer = large_rust();
        let state = SyntaxState {
            language: LanguageRegistry::new().by_name("rust"),
            ..SyntaxState::default()
        };
        let at = buffer.len() / 2;
        let line = buffer.rope().byte_to_line(at);
        let start = buffer.rope().line_to_byte(line);
        let end = buffer.rope().line_to_byte(line + 20);

        let spans = state.highlights(&buffer, start..end);

        assert!(
            spans
                .iter()
                .any(|span| span.highlight == Highlight::Keyword)
        );
        assert!(
            spans
                .iter()
                .all(|span| start <= span.range.start && span.range.end <= end)
        );
        assert_eq!(state.windows.borrow().len(), 1);
        // The same stretch serves the lines next to it, and the next frames.
        state.highlights(&buffer, end..end + 200);
        assert_eq!(state.windows.borrow().len(), 1);
        // A far place has one of its own.
        state.highlights(&buffer, 0..200);
        assert_eq!(state.windows.borrow().len(), 2);

        // An edit makes them out of date, and the text is colored from a new one.
        buffer
            .edit([Edit {
                range: start..start,
                text: "// note
"
                .to_owned(),
            }])
            .expect("an edit that fits");
        let spans = state.highlights(&buffer, start..start + 8);
        assert!(
            spans
                .iter()
                .any(|span| span.highlight == Highlight::Comment)
        );
        assert_eq!(state.windows.borrow().len(), 1);
    }
}
