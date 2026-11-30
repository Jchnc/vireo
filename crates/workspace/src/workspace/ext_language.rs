//! Asking the language providers of extensions, and merging what they answer with what language
//! servers answer.
//!
//! The contract: a provider is only asked when an extension registered one for the document, so
//! a window without them pays for a lookup that reads an atomic. A request is made when the
//! interface needs the answer, never per keystroke unless the provider asked for typing. It
//! runs on the extension's thread with a deadline, is cancelled when the task that waits for it
//! goes away, and is never waited for past the deadline. What a language server answers is not
//! held back for it: once the server has answered, a provider is given [`GRACE`] more to
//! finish.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use std::collections::{HashMap, HashSet};

use futures::future::{Either, join_all, select};
use ropey::Rope;
use vireo_editor_view::EditorView;
use vireo_extensions::{
    CancelOnDrop, Document, Location, Position, Provided, ProviderInfo, ProviderKind,
    ProviderRequest, Provision, Query, Request,
};
use vireo_lsp::lsp_types;
use vireo_ui::gpui::{App, BackgroundExecutor, Context, Entity, EntityId, Task, Window};

use super::Workspace;
use crate::extensions;

/// How long typing rests before a list that was only some of the matches is asked for again.
const INCOMPLETE_PAUSE: Duration = Duration::from_millis(120);

/// What the window keeps of the questions it asked providers.
#[derive(Default)]
pub(super) struct ExtLanguage {
    /// The documents whose completion list is only some of what fits.
    incomplete: HashSet<EntityId>,
    /// The wait before such a list is asked for again.
    retry: HashMap<EntityId, Task<()>>,
    /// The documents that show inlay hints or folding ranges of providers, which are taken
    /// away when there is no provider left.
    hinted: HashSet<EntityId>,
    folded: HashSet<EntityId>,
}

impl ExtLanguage {
    /// Notes whether the hints shown for the document `id` include those of providers. Whether
    /// they did, and now do not: then they are to be taken away.
    pub(super) fn note_hints(&mut self, id: EntityId, provided: bool) -> bool {
        if provided {
            self.hinted.insert(id);
            false
        } else {
            self.hinted.remove(&id)
        }
    }

    /// The same for folding ranges.
    pub(super) fn note_folds(&mut self, id: EntityId, provided: bool) -> bool {
        if provided {
            self.folded.insert(id);
            false
        } else {
            self.folded.remove(&id)
        }
    }

    /// Notes whether the list shown for the document `id` asks to be asked for again as typing
    /// goes on.
    pub(super) fn set_incomplete(&mut self, id: EntityId, incomplete: bool) {
        if incomplete {
            self.incomplete.insert(id);
        } else {
            self.incomplete.remove(&id);
            self.retry.remove(&id);
        }
    }
}

impl Workspace {
    /// Does what a script asked about its language features: a provider was registered, or a
    /// collection reported diagnostics.
    pub(super) fn language_request(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            Request::ProvidersChanged { .. } => self.refresh_ext_features(window, cx),
            Request::Diagnostics {
                extension,
                collection,
                file,
                text,
                items,
                ..
            } => self.set_extension_diagnostics((&extension, &collection), &file, text, items, cx),
            Request::ClearDiagnostics {
                extension,
                collection,
                file,
            } => self.clear_extension_collection((&extension, &collection), file.as_deref(), cx),
            _ => {}
        }
    }

    /// Asks the providers of extensions again for what the open documents show: symbols, hints
    /// and folds. A script registered a provider, or an extension started over, so what was
    /// asked before was asked of none or of the old ones.
    pub(super) fn refresh_ext_features(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.refresh_ext_features_of(editor, window, cx);
        }
    }

    /// [`Self::refresh_ext_features_of`] for a document that was just opened, which asks nothing
    /// when no extension provides anything.
    pub(super) fn refresh_ext_features_on_open(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ProviderKind::ALL
            .into_iter()
            .any(|kind| extensions::has_providers(kind, cx))
        {
            self.refresh_ext_features_of(editor, window, cx);
        }
    }

    /// [`Self::refresh_ext_features`] for one document, as when it is opened.
    pub(super) fn refresh_ext_features_of(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.schedule_outline(editor, window, cx);
        self.schedule_inlay_hints(editor, Duration::ZERO, window, cx);
        self.schedule_fold_ranges(editor, Duration::ZERO, window, cx);
        self.schedule_code_lens(editor, Duration::ZERO, window, cx);
        // The characters whose typing asks the signature providers of the document.
        let triggers: Vec<char> = providers_for(ProviderKind::SignatureHelp, editor, cx)
            .into_iter()
            .flat_map(|provider| provider.triggers)
            .collect();
        editor.update(cx, |view, _| view.set_signature_triggers(triggers));
    }

    /// The text of `editor` changed: a completion list that was only some of the matches is
    /// asked for again once typing rests.
    pub(super) fn ext_text_changed(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.doc_id(editor);
        if !self.ext_language.incomplete.contains(&id) {
            return;
        }
        if !editor.read(cx).completion_open() {
            self.ext_language.set_incomplete(id, false);
            return;
        }
        let editor = editor.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(INCOMPLETE_PAUSE).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.ext_language.retry.remove(&id);
                if editor.read(cx).completion_open() {
                    let head = editor.read(cx).editor().selections().newest().head;
                    this.lsp_complete(&editor, head, None, window, cx);
                }
            });
        });
        self.ext_language.retry.insert(id, task);
    }
}

/// How much longer a provider has to answer once the language server has.
pub(super) const GRACE: Duration = Duration::from_millis(30);

/// The byte offset of `position` in `rope`: a column past the end of its line is the end of the
/// line, and a line past the end is the end of the text.
pub(super) fn offset_at(rope: &Rope, position: Position) -> usize {
    let line = position.line as usize;
    if line >= rope.len_lines() {
        return rope.len_bytes();
    }
    let text = rope.line(line);
    let breaks = text
        .chars_at(text.len_chars())
        .reversed()
        .take_while(|c| matches!(c, '\n' | '\r'))
        .count();
    let column = (position.column as usize).min(text.len_chars() - breaks);
    rope.char_to_byte(rope.line_to_char(line) + column)
}

/// The line and character column of the byte `offset` in `rope`.
pub(super) fn position_at(rope: &Rope, offset: usize) -> Position {
    let offset = offset.min(rope.len_bytes());
    let line = rope.byte_to_line(offset);
    let column = rope.byte_to_char(offset) - rope.line_to_char(line);
    Position::new(
        u32::try_from(line).unwrap_or(u32::MAX),
        u32::try_from(column).unwrap_or(u32::MAX),
    )
}

/// The byte range between two positions of `rope`.
pub(super) fn byte_range(rope: &Rope, from: Position, to: Position) -> Range<usize> {
    offset_at(rope, from)..offset_at(rope, to)
}

/// `position` as the position of a language server that counts in UTF-16 units, in `rope`.
pub(super) fn lsp_position(rope: &Rope, position: Position) -> lsp_types::Position {
    let offset = offset_at(rope, position);
    let line = rope.byte_to_line(offset);
    let start = rope.line_to_char(line);
    let units = rope
        .slice(start..rope.byte_to_char(offset))
        .chars()
        .map(char::len_utf16)
        .sum::<usize>();
    lsp_types::Position::new(
        u32::try_from(line).unwrap_or(u32::MAX),
        u32::try_from(units).unwrap_or(u32::MAX),
    )
}

/// The document of `view` as a provider is asked about it.
pub(super) fn document_of(view: &EditorView) -> Document {
    let buffer = view.editor().buffer();
    Document {
        path: view.path().map(|path| path.display().to_string()),
        language: view.language().map(|language| language.name().to_owned()),
        version: buffer.version(),
        text: buffer.rope().clone(),
    }
}

/// The providers of `kind` for the document of `editor`.
pub(super) fn providers_for(
    kind: ProviderKind,
    editor: &Entity<EditorView>,
    cx: &App,
) -> Vec<ProviderInfo> {
    if !extensions::has_providers(kind, cx) {
        return Vec::new();
    }
    let view = editor.read(cx);
    let path = view.path().map(|path| path.display().to_string());
    let language = view.language().map(|language| language.name().to_owned());
    extensions::language_providers(kind, language.as_deref(), path.as_deref(), cx)
}

/// A place a provider pointed at, as a path and a range of a language server that counts UTF-16
/// units, which is how the window opens places. `current` is the document the question was
/// about: the place of a location without a path, and the text its columns are read in. A
/// relative path is of the folder `root`.
pub(super) fn place_of(
    location: &Location,
    current: (&Path, &Rope),
    root: Option<&Path>,
) -> (PathBuf, lsp_types::Range) {
    let (path, rope) = current;
    let target = match &location.path {
        None => path.to_path_buf(),
        Some(given) => {
            let given = PathBuf::from(given);
            match root {
                Some(root) if given.is_relative() => root.join(given),
                _ => given,
            }
        }
    };
    let range = if target == path {
        lsp_types::Range::new(
            lsp_position(rope, location.span.from),
            lsp_position(rope, location.span.to),
        )
    } else {
        // The text of another file is not at hand: its columns are taken as UTF-16 units,
        // which they are unless the line has characters outside the Basic Multilingual Plane.
        let point = |at: Position| lsp_types::Position::new(at.line, at.column);
        lsp_types::Range::new(point(location.span.from), point(location.span.to))
    };
    (target, range)
}

/// What an answer says and who gave it.
pub(super) struct Answer {
    /// Id of the extension.
    pub extension: String,
    /// What it answered.
    pub provided: Provided,
}

/// Questions asked of providers and not answered yet. The requests are cancelled when this is
/// dropped, so the task that waits for it need only be dropped to withdraw them.
pub(super) struct Round {
    asked: Vec<(ProviderInfo, Provision)>,
    started: Instant,
    _guard: CancelOnDrop,
}

impl Round {
    /// Asks every provider of `kind` for the document of `editor`; `None` when there is none.
    pub(super) fn ask(
        kind: ProviderKind,
        editor: &Entity<EditorView>,
        (query, indentation): (Query, Option<(u32, bool)>),
        cx: &App,
    ) -> Option<Self> {
        Self::ask_providers(
            providers_for(kind, editor, cx),
            editor,
            (query, indentation),
            cx,
        )
    }

    /// Asks `providers` for the document of `editor`.
    pub(super) fn ask_providers(
        providers: Vec<ProviderInfo>,
        editor: &Entity<EditorView>,
        (query, indentation): (Query, Option<(u32, bool)>),
        cx: &App,
    ) -> Option<Self> {
        if providers.is_empty() {
            return None;
        }
        let document = document_of(editor.read(cx));
        let guard = CancelOnDrop::new();
        let asked: Vec<_> = providers
            .into_iter()
            .filter_map(|provider| {
                let request = ProviderRequest {
                    document: document.clone(),
                    query: query.clone(),
                    cancel: guard.handle(),
                    indentation,
                };
                let provision = extensions::ask_provider(&provider, request, cx)?;
                Some((provider, provision))
            })
            .collect();
        (!asked.is_empty()).then(|| Self {
            asked,
            started: Instant::now(),
            _guard: guard,
        })
    }

    /// [`Self::collect`] for a round that may not be: nothing is answered by nobody.
    pub(super) async fn gather(
        round: Option<Self>,
        within: Option<Duration>,
        executor: &BackgroundExecutor,
    ) -> Collected {
        match round {
            Some(round) => round.collect(within, executor).await,
            None => Collected::default(),
        }
    }

    /// Waits for the answers, each until its provider's deadline, or at most `within` longer
    /// when that is given. A provider that does not answer in time, is gone or has nothing to
    /// say is left out.
    pub(super) async fn collect(
        self,
        within: Option<Duration>,
        executor: &BackgroundExecutor,
    ) -> Collected {
        let Self {
            asked,
            started,
            _guard,
        } = self;
        let waits = asked.into_iter().map(|(provider, provision)| {
            let left = provision.deadline.saturating_sub(started.elapsed());
            let wait = within.map_or(left, |within| left.min(within));
            let timer = executor.timer(wait);
            async move {
                match select(provision.answer, Box::pin(timer)).await {
                    Either::Left((Ok(answer), _)) => Some((provider.extension, answer)),
                    _ => None,
                }
            }
        });
        let mut collected = Collected::default();
        for (extension, answer) in join_all(waits).await.into_iter().flatten() {
            match answer {
                Ok(provided) => collected.answers.push(Answer {
                    extension,
                    provided,
                }),
                Err(message) => collected.failures.push((extension, message)),
            }
        }
        collected
    }
}

/// What the providers answered, and what was wrong with those that were wrong.
#[derive(Default)]
pub(super) struct Collected {
    answers: Vec<Answer>,
    failures: Vec<(String, String)>,
}

impl Collected {
    /// The answers. What was wrong with a provider is recorded with its extension, where its
    /// row and page show it, and not as a notice: a provider is asked all the time.
    pub(super) fn into_answers(self, cx: &mut App) -> Vec<Answer> {
        for (extension, message) in &self.failures {
            extensions::provider_failed(extension, message, cx);
        }
        self.answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_characters_and_offsets_count_bytes() {
        let rope = Rope::from_str("aé😀x\nsecond\n");
        // 'é' is 2 bytes, the emoji 4.
        assert_eq!(offset_at(&rope, Position::new(0, 3)), 7);
        assert_eq!(position_at(&rope, 7), Position::new(0, 3));
        assert_eq!(offset_at(&rope, Position::new(1, 2)), 11);
        assert_eq!(position_at(&rope, 11), Position::new(1, 2));
    }

    #[test]
    fn places_outside_the_text_are_clamped() {
        let rope = Rope::from_str("ab\ncd");
        assert_eq!(offset_at(&rope, Position::new(0, 99)), 2);
        assert_eq!(offset_at(&rope, Position::new(9, 0)), 5);
        assert_eq!(position_at(&rope, 99), Position::new(1, 2));
    }

    #[test]
    fn a_language_server_counts_utf16_units() {
        let rope = Rope::from_str("a😀b\n");
        // The emoji is one character and two units.
        assert_eq!(
            lsp_position(&rope, Position::new(0, 2)),
            lsp_types::Position::new(0, 3)
        );
        assert_eq!(
            byte_range(&rope, Position::new(0, 1), Position::new(0, 2)),
            1..5
        );
    }
}
