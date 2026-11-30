//! What happens to work that was not saved when a tab, a group of tabs or the
//! window closes: one question for everything at stake, whether it is a file
//! or a request, and then the saving it asks for.
//!
//! Closings that can lose work end in [`Workspace::resolve_unsaved`], which
//! asks with the shared [`vireo_ui::unsaved`] dialog and runs what comes
//! next only when nothing is lost against the user's will.

use std::collections::HashSet;
use std::time::Duration;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{App, Context, Entity, EntityId, Window};
use vireo_ui::unsaved::{self, Unsaved, Verdict};

use super::{TabKey, Then, Workspace, file_name, is_dirty};
use crate::chirp::ChirpView;

/// How long a request is waited for to be written, in steps of
/// [`SAVE_STEP`].
const SAVE_STEPS: usize = 200;

/// How often the tab of a request is asked whether it was written.
const SAVE_STEP: Duration = Duration::from_millis(50);

/// Something a tab holds that has changes nobody saved.
#[derive(Clone)]
pub(super) enum Dirty {
    /// A document of the editor.
    Editor(Entity<EditorView>),
    /// A request of the HTTP client.
    Request(Entity<ChirpView>),
    /// A file an extension's page edits, by its tab.
    Page(EntityId, String),
}

impl Dirty {
    /// How the dialog names it.
    fn unsaved(&self, cx: &App) -> Unsaved {
        match self {
            Self::Editor(editor) => Unsaved::file(file_name(editor.read(cx).path())),
            Self::Request(view) => Unsaved::request(view.read(cx).name(cx)),
            Self::Page(_, name) => Unsaved::file(name.clone()),
        }
    }

    /// Whether it is written without asking: the notes and ideas of the
    /// scratchpad are thoughts, kept saved whatever the user chooses.
    fn is_kept_saved(&self, cx: &App) -> bool {
        match self {
            Self::Editor(editor) => editor
                .read(cx)
                .path()
                .is_some_and(Workspace::is_scratch_note),
            Self::Request(_) | Self::Page(..) => false,
        }
    }
}

/// Splits `items` into those that are written without asking and those that
/// the user decides about, each in the order they came.
fn split_kept<T>(items: Vec<T>, kept: impl Fn(&T) -> bool) -> (Vec<T>, Vec<T>) {
    items.into_iter().partition(kept)
}

/// The documents among `views`, one view for each, whose changes closing all
/// of `views` together would give up: those that are modified and not shown
/// by a view that stays.
fn given_up<T: Clone>(
    views: &[T],
    id: impl Fn(&T) -> EntityId,
    stays_shown: impl Fn(EntityId, &[EntityId]) -> bool,
    host_of: impl Fn(EntityId) -> EntityId,
    modified: impl Fn(&T) -> bool,
) -> Vec<T> {
    let closing: Vec<EntityId> = views.iter().map(&id).collect();
    let mut seen = HashSet::new();
    views
        .iter()
        .filter(|view| modified(view) && !stays_shown(id(view), &closing))
        .filter(|view| seen.insert(host_of(id(view))))
        .cloned()
        .collect()
}

impl Workspace {
    /// What closing `editors` and the request tabs `requests` together would
    /// lose, in the order of the tabs: the files first, then the requests.
    pub(super) fn dirty_of(
        &self,
        editors: &[Entity<EditorView>],
        requests: &[TabKey],
        cx: &App,
    ) -> Vec<Dirty> {
        let editors = given_up(
            editors,
            Entity::entity_id,
            |view, closing| self.docs.stays_shown(view, closing),
            |view| self.docs.host_of(view),
            |editor| is_dirty(editor, cx),
        );
        let pages = requests.iter().filter_map(|key| match key {
            TabKey::Page(id) if self.surface_is_dirty(*key) => {
                let name = self.surface_label(*key).map(|(name, _)| name.to_string());
                Some(Dirty::Page(*id, name.unwrap_or_default()))
            }
            _ => None,
        });
        let requests = requests
            .iter()
            .filter_map(|key| self.request_for(*key))
            .filter(|view| view.read(cx).is_dirty(cx))
            .cloned();
        editors
            .into_iter()
            .map(Dirty::Editor)
            .chain(requests.map(Dirty::Request))
            .chain(pages)
            .collect()
    }

    /// Asks what to do with the unsaved `items`, then runs `then`: after
    /// they were written when the answer is Save, at once when it is
    /// Discard, never when it is Cancel or a write fails. With no items it
    /// runs at once.
    pub(super) fn resolve_unsaved(
        &mut self,
        items: Vec<Dirty>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let (kept, asked) = split_kept(items, |item| item.is_kept_saved(cx));
        if kept.is_empty() {
            self.ask_unsaved(asked, window, cx, then);
        } else {
            let after: Then = Box::new(move |this, window, cx| {
                this.ask_unsaved(asked, window, cx, then);
            });
            self.save_dirty_then(kept, window, cx, after);
        }
    }

    /// The question itself, for items the user decides about.
    fn ask_unsaved(
        &mut self,
        items: Vec<Dirty>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if items.is_empty() {
            then(self, window, cx);
            return;
        }
        // One thing at stake is shown first, so the question is about what is in front.
        if let [only] = items.as_slice() {
            self.reveal_dirty(only, window, cx);
        }
        let things: Vec<Unsaved> = items.iter().map(|item| item.unsaved(cx)).collect();
        let verdict = unsaved::ask(window, cx, &things);
        cx.spawn_in(window, async move |this, cx| {
            let verdict = verdict.await;
            let _ = this.update_in(cx, |this, window, cx| match verdict {
                Verdict::Save => this.save_dirty_then(items, window, cx, then),
                Verdict::Discard => then(this, window, cx),
                Verdict::Cancel => {}
            });
        })
        .detach();
    }

    /// Brings the tab of `item` forward.
    fn reveal_dirty(&mut self, item: &Dirty, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            Dirty::Editor(editor) => self.activate_editor(editor, window, cx),
            Dirty::Request(view) => self.show_request_tab(view.entity_id(), window, cx),
            Dirty::Page(id, _) => self.show_surface_tab(*id, window, cx),
        }
    }

    /// Writes each of `items` in turn, then runs `then`. It stops, without
    /// running `then`, at the first that is cancelled or fails.
    fn save_dirty_then(
        &mut self,
        mut items: Vec<Dirty>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        if items.is_empty() {
            then(self, window, cx);
            return;
        }
        let item = items.remove(0);
        let next: Then = Box::new(move |this, window, cx| {
            this.save_dirty_then(items, window, cx, then);
        });
        self.reveal_dirty(&item, window, cx);
        match item {
            Dirty::Editor(editor) => self.save_then(&editor, window, cx, next),
            Dirty::Request(view) => {
                view.update(cx, ChirpView::save);
                Self::when_request_clean(&view, window, cx, next);
            }
            Dirty::Page(id, _) => self.save_surface_then(id, window, cx, next),
        }
    }

    /// Runs `then` once the request of `view` was written, which takes a moment on another
    /// thread, and never when it asks for a name and is dismissed.
    fn when_request_clean(
        view: &Entity<ChirpView>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let view = view.clone();
        cx.spawn_in(window, async move |this, cx| {
            for _ in 0..SAVE_STEPS {
                if view.update(cx, |view, cx| !view.is_dirty(cx)) {
                    let _ = this.update_in(cx, |this, window, cx| then(this, window, cx));
                    return;
                }
                cx.background_executor().timer(SAVE_STEP).await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(number: u64) -> EntityId {
        EntityId::from(number)
    }

    #[test]
    fn a_document_shown_elsewhere_is_not_given_up() {
        // Views 1 and 2 show one document, which a view that is not closing shows
        // too; 3 shows another.
        let views = [1_u64, 2, 3];
        let host = |view: EntityId| if view == id(3) { id(3) } else { id(1) };
        let shown_elsewhere = |view: EntityId, _: &[EntityId]| host(view) == id(1);
        let lost = given_up(&views, |n| id(*n), shown_elsewhere, host, |_| true);
        assert_eq!(lost, [3]);
    }

    #[test]
    fn a_document_closed_with_all_its_views_is_asked_about_once() {
        let views = [1_u64, 2, 3];
        let host = |view: EntityId| if view == id(3) { id(3) } else { id(1) };
        let nothing_stays = |_: EntityId, _: &[EntityId]| false;
        let lost = given_up(&views, |n| id(*n), nothing_stays, host, |_| true);
        assert_eq!(lost, [1, 3]);
    }

    #[test]
    fn a_saved_document_is_not_asked_about() {
        let views = [1_u64, 2];
        let nothing_stays = |_: EntityId, _: &[EntityId]| false;
        let lost = given_up(&views, |n| id(*n), nothing_stays, |view| view, |n| *n == 2);
        assert_eq!(lost, [2]);
    }

    #[test]
    fn what_is_kept_saved_is_split_off_in_order() {
        let (kept, asked) = split_kept(vec![1, 2, 3, 4, 5], |n| n % 2 == 0);
        assert_eq!(kept, [2, 4]);
        assert_eq!(asked, [1, 3, 5]);
    }
}
