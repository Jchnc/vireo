//! Which views show which document.
//!
//! A document is opened in one view, its host, which keeps what the window
//! knows of the document: the language server's copy of it, its symbols, its
//! git base. Splitting adds views of the same document in other groups.
//! The host stays, out of sight, after its own tab is closed while others
//! remain; the document closes with its last view.

use vireo_ui::gpui::EntityId;

/// What closing a view did to its document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Closed {
    /// Other views remain. The host lives on, hidden when it was the view
    /// closed.
    View { host: EntityId },
    /// It was the last view: the document is gone with its host.
    Document { host: EntityId },
}

#[derive(Debug)]
struct Document {
    host: EntityId,
    /// The views that are in a tab, in the order they were opened. The host
    /// is among them while its tab is.
    views: Vec<EntityId>,
}

/// The documents of a window and the views that show them.
#[derive(Debug, Default)]
pub(super) struct Documents(Vec<Document>);

impl Documents {
    /// Starts a document hosted by `host`, which is shown in a tab.
    pub(super) fn open(&mut self, host: EntityId) {
        self.0.push(Document {
            host,
            views: vec![host],
        });
    }

    /// Notes another view, in a tab, of the document hosted by `host`.
    pub(super) fn add_view(&mut self, host: EntityId, view: EntityId) {
        if let Some(document) = self.0.iter_mut().find(|document| document.host == host) {
            document.views.push(view);
        }
    }

    fn of(&self, view: EntityId) -> Option<&Document> {
        self.0
            .iter()
            .find(|document| document.host == view || document.views.contains(&view))
    }

    /// The host of the document `view` shows; the view itself when unknown.
    pub(super) fn host_of(&self, view: EntityId) -> EntityId {
        self.of(view).map_or(view, |document| document.host)
    }

    /// Whether `view` is the host of its document.
    pub(super) fn is_host(&self, view: EntityId) -> bool {
        self.host_of(view) == view
    }

    /// Whether the document of `view` is shown in other views than it.
    pub(super) fn has_other_views(&self, view: EntityId) -> bool {
        self.of(view)
            .is_some_and(|document| document.views.iter().any(|other| *other != view))
    }

    /// Whether the document of `view` is still shown once the views `closing`
    /// are closed together: closing only some of its views gives nothing up.
    pub(super) fn stays_shown(&self, view: EntityId, closing: &[EntityId]) -> bool {
        self.of(view)
            .is_some_and(|document| document.views.iter().any(|other| !closing.contains(other)))
    }

    /// The views of the document hosted by `host` that are in a tab.
    #[cfg(test)]
    pub(super) fn views_of(&self, host: EntityId) -> &[EntityId] {
        self.0
            .iter()
            .find(|document| document.host == host)
            .map_or(&[], |document| &document.views)
    }

    /// Takes `view` out of its document, as its tab closes.
    pub(super) fn close(&mut self, view: EntityId) -> Closed {
        let Some(at) = self
            .0
            .iter()
            .position(|document| document.host == view || document.views.contains(&view))
        else {
            return Closed::Document { host: view };
        };
        let document = &mut self.0[at];
        document.views.retain(|other| *other != view);
        let host = document.host;
        if document.views.is_empty() {
            self.0.remove(at);
            Closed::Document { host }
        } else {
            Closed::View { host }
        }
    }

    /// Whether the document hosted by `host` is open.
    #[cfg(test)]
    pub(super) fn is_open(&self, host: EntityId) -> bool {
        self.0.iter().any(|document| document.host == host)
    }
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::EntityId;

    use super::*;

    /// Ids for views numbered from one.
    fn id(number: u64) -> EntityId {
        EntityId::from(number)
    }

    /// A document hosted by 1, also shown by 2 and 3.
    fn shown_three_times() -> Documents {
        let mut documents = Documents::default();
        documents.open(id(1));
        documents.add_view(id(1), id(2));
        documents.add_view(id(1), id(3));
        documents
    }

    #[test]
    fn every_view_finds_the_host() {
        let documents = shown_three_times();
        assert_eq!(documents.host_of(id(2)), id(1));
        assert_eq!(documents.host_of(id(1)), id(1));
        assert!(documents.is_host(id(1)) && !documents.is_host(id(3)));
        // A view that is not known stands for itself.
        assert_eq!(documents.host_of(id(9)), id(9));
    }

    #[test]
    fn a_view_with_company_closes_without_closing_the_document() {
        let mut documents = shown_three_times();
        assert!(documents.has_other_views(id(2)));
        assert_eq!(documents.close(id(2)), Closed::View { host: id(1) });
        assert_eq!(documents.views_of(id(1)), [id(1), id(3)]);
    }

    #[test]
    fn a_document_is_given_up_only_when_all_its_views_close_together() {
        let documents = shown_three_times();
        assert!(documents.stays_shown(id(2), &[id(2)]));
        assert!(documents.stays_shown(id(2), &[id(1), id(2)]));
        assert!(!documents.stays_shown(id(2), &[id(1), id(2), id(3)]));
    }

    #[test]
    fn the_host_stays_hidden_after_its_own_tab_closes() {
        let mut documents = shown_three_times();
        assert_eq!(documents.close(id(1)), Closed::View { host: id(1) });
        assert!(documents.is_open(id(1)));
        assert_eq!(documents.host_of(id(2)), id(1));
        assert_eq!(documents.views_of(id(1)), [id(2), id(3)]);
        // Views opened later still join it.
        documents.add_view(id(1), id(4));
        assert!(documents.has_other_views(id(4)));
    }

    #[test]
    fn the_last_view_closes_the_document() {
        let mut documents = shown_three_times();
        documents.close(id(1));
        documents.close(id(3));
        assert!(!documents.has_other_views(id(2)));
        assert_eq!(documents.close(id(2)), Closed::Document { host: id(1) });
        assert!(!documents.is_open(id(1)));
        // What is gone is not found any more.
        assert_eq!(documents.host_of(id(2)), id(2));
    }

    #[test]
    fn a_document_with_one_view_is_closed_at_once() {
        let mut documents = Documents::default();
        documents.open(id(5));
        assert!(!documents.has_other_views(id(5)));
        assert_eq!(documents.close(id(5)), Closed::Document { host: id(5) });
    }

    #[test]
    fn documents_do_not_share_their_views() {
        let mut documents = shown_three_times();
        documents.open(id(7));
        documents.add_view(id(7), id(8));
        assert_eq!(documents.host_of(id(8)), id(7));
        assert_eq!(documents.close(id(7)), Closed::View { host: id(7) });
        assert_eq!(documents.views_of(id(1)).len(), 3);
    }
}
