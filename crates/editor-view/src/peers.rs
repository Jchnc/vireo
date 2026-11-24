//! Several views of one document.
//!
//! A document shown twice, as in two split groups, has one text, history and
//! saved state, shared through [`Editor::share`], and a view for each place
//! it shows in. What the views keep to themselves is what belongs to a place:
//! cursors, scroll, folds, the find bar and popups. What belongs to the
//! document, such as the diagnostics, the changes against the last commit,
//! the syntax tree or the inlay hints, is set once, through any view, and
//! passed on to the others at once.
//!
//! Views know each other through a shared list, in the order they were made.
//! The first one still alive is the owner of the work that would otherwise be
//! done once for each view: parsing, and working out what can fold.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ropey::Rope;
use vireo_language::{FoldRange, Language, Runnable, Syntax};
use vireo_ui::gpui::{Context, Entity, EntityId, WeakEntity, Window};

use crate::appearance::Appearance;
use crate::blame::InlineBlame;
use crate::changes::Changes;
use crate::features::DiagnosticSet;
use crate::inlays::Inlays;
use crate::runs::RunState;
use crate::view::EditorView;

/// The views of one document, which every one of them holds.
#[derive(Clone, Default)]
pub(crate) struct Peers(Rc<RefCell<Vec<WeakEntity<EditorView>>>>);

impl Peers {
    /// The list of a document whose first view is `view`.
    pub(crate) fn of(view: WeakEntity<EditorView>) -> Self {
        Self(Rc::new(RefCell::new(vec![view])))
    }

    pub(crate) fn join(&self, view: WeakEntity<EditorView>) {
        self.0.borrow_mut().push(view);
    }

    /// The views that are alive, in the order they were made; the ones that
    /// are gone are forgotten.
    pub(crate) fn alive(&self) -> Vec<Entity<EditorView>> {
        let mut views = self.0.borrow_mut();
        views.retain(|view| view.upgrade().is_some());
        views.iter().filter_map(WeakEntity::upgrade).collect()
    }

    /// The views other than `me`.
    pub(crate) fn others(&self, me: EntityId) -> Vec<Entity<EditorView>> {
        let mut views = self.alive();
        views.retain(|view| view.entity_id() != me);
        views
    }

    /// Whether `me` is the first view alive, which does the work all the
    /// views share. Asked every frame, so it allocates nothing.
    pub(crate) fn leads(&self, me: EntityId) -> bool {
        let views = self.0.borrow();
        views
            .iter()
            .find_map(WeakEntity::upgrade)
            .is_none_or(|first| first.entity_id() == me)
    }
}

/// What a view holds that belongs to the document rather than to the place
/// it shows in, for a new view to start from.
pub(crate) struct DocumentData {
    path: Option<PathBuf>,
    language: Option<Arc<Language>>,
    syntax: Option<(Syntax, Rope, u64)>,
    diagnostics: Vec<DiagnosticSet>,
    changes: Changes,
    blame: InlineBlame,
    inlays: Inlays,
    runs: (Vec<Runnable>, u64, HashMap<String, RunState>),
    folds: Option<(Vec<FoldRange>, u64, bool)>,
    appearance: Appearance,
    soft_wrap: bool,
}

impl EditorView {
    /// A view of the document `source` shows, for another place: it starts
    /// with the cursors, appearance and everything the document has of
    /// `source`, and from then on follows the document.
    pub fn peer_of(source: &Entity<Self>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (editor, peers, data) = source.update(cx, |source, _| {
            (
                source.editor.share(),
                source.peers.clone(),
                source.document_data(),
            )
        });
        let mut view = Self::new(editor, window, cx);
        peers.join(cx.weak_entity());
        view.peers = peers;
        view.adopt(data, cx);
        view
    }

    /// The views of this document other than this one.
    pub fn peers(&self) -> Vec<Entity<Self>> {
        self.peers.others(self.id)
    }

    /// Whether `other` shows the same document.
    pub fn shows_document_of(&self, other: &Self) -> bool {
        self.editor.shares_text_with(&other.editor)
    }

    pub(crate) fn document_data(&mut self) -> DocumentData {
        self.sync_folds();
        DocumentData {
            path: self.path.clone(),
            language: self.syntax.language().cloned(),
            syntax: self.syntax.snapshot(),
            diagnostics: self.features.diagnostic_sets(),
            changes: self.changes.shared(),
            blame: self.blame.shared(),
            inlays: self.inlays.clone(),
            runs: self.runs.shared(),
            folds: self.folds.shared_ranges(),
            appearance: self.appearance,
            soft_wrap: self.soft_wrap,
        }
    }

    fn adopt(&mut self, data: DocumentData, cx: &mut Context<Self>) {
        self.path = data.path;
        self.appearance = data.appearance;
        self.soft_wrap = data.soft_wrap;
        self.features.set_diagnostic_sets(data.diagnostics);
        self.changes = data.changes;
        self.blame = data.blame;
        self.inlays = data.inlays;
        let (items, version, states) = data.runs;
        self.runs.set(items, version);
        self.runs.set_states(states);
        self.adopt_syntax(data.language, data.syntax);
        if let Some((ranges, version, from_server)) = data.folds {
            self.folds
                .install(ranges, version, &self.editor.buffer(), from_server);
        }
        cx.notify();
    }

    /// Runs `apply` on every other view of the document.
    pub(crate) fn tell_peers(
        &self,
        cx: &mut Context<Self>,
        apply: impl Fn(&mut Self, &mut Context<Self>),
    ) {
        for peer in self.peers.others(cx.entity_id()) {
            peer.update(cx, |peer, cx| apply(peer, cx));
        }
    }

    /// Whether this view does the work the views of a document share.
    pub(crate) fn leads(&self) -> bool {
        self.peers.leads(self.id)
    }

    /// An edit was made through another view: the selections, folds and
    /// find results follow it.
    pub(crate) fn follow_edit(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.editor.follow() {
            return;
        }
        self.sync_folds();
        self.marked = None;
        self.clear_hover();
        // The view that does the shared work may not be drawn, as when its
        // tab is closed while others show the document; it does not wait
        // for a frame to bring the tree and the fold ranges up to date. The
        // tree is passed on to every other view, the one that edited among
        // them, which is being updated now: the parse waits until that is
        // over.
        if self.leads() {
            cx.defer_in(window, |this, _, cx| this.reparse(cx));
            self.schedule_fold_ranges(cx);
        }
        if self.find.is_some() {
            self.refresh_find(false, false, window, cx);
        }
        cx.notify();
    }

    /// Tells the other views that the text changed through this one.
    pub(crate) fn text_changed(&self, window: &Window, cx: &mut Context<Self>) {
        self.tell_peers(cx, |peer, cx| peer.follow_edit(window, cx));
    }
}
