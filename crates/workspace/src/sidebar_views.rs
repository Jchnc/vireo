//! Which views of the sidebar the view rail offers, and in what order.
//!
//! Every view stays reachable from the command palette, the View menu and
//! its shortcut whether or not the rail shows it; the choice is only about
//! what is on the rail. It is kept with the rest of what Vireo remembers,
//! and is the same in every window.

use serde::{Deserialize, Serialize};

use crate::extension_views::ViewId;
use crate::view_state::SidebarPane;

/// Every view, in the order the rail offers them until the user arranges them.
pub(crate) const DEFAULT_ORDER: [SidebarPane; 10] = [
    SidebarPane::Explorer,
    SidebarPane::Search,
    SidebarPane::SourceControl,
    SidebarPane::Testing,
    SidebarPane::Debug,
    SidebarPane::Requests,
    SidebarPane::Bookmarks,
    SidebarPane::Scratchpad,
    SidebarPane::Remote,
    SidebarPane::Extensions,
];

/// What the user chose to show on the rail and in which order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ViewPrefs {
    /// The views put away.
    hidden: Vec<SidebarPane>,
    /// The order the user gave: the views in it first, any that it lacks after them in the
    /// default order.
    order: Vec<SidebarPane>,
    /// The views extensions contribute at the moment, which follow the built-in ones. Not
    /// remembered: the extensions installed say.
    #[serde(skip)]
    extensions: Vec<SidebarPane>,
}

impl ViewPrefs {
    /// Whether nothing was changed from the defaults.
    pub(crate) fn is_default(&self) -> bool {
        self.hidden.is_empty() && self.order.is_empty()
    }

    /// Sets the views extensions contribute. One an extension no longer contributes drops out
    /// of the rail, and comes back in the place the user gave it if the extension does.
    pub(crate) fn set_extension_views(&mut self, views: impl IntoIterator<Item = ViewId>) {
        self.extensions = views.into_iter().map(SidebarPane::ExtensionView).collect();
    }

    /// Whether `view` is one the rail can offer: every built-in one, and the extensions'
    /// that are there.
    fn is_offered(&self, view: SidebarPane) -> bool {
        !matches!(view, SidebarPane::ExtensionView(_)) || self.extensions.contains(&view)
    }

    /// Every view in the order shown, the hidden ones among them.
    pub(crate) fn arranged(&self) -> Vec<SidebarPane> {
        let mut views: Vec<SidebarPane> =
            Vec::with_capacity(DEFAULT_ORDER.len() + self.extensions.len());
        for view in self
            .order
            .iter()
            .chain(&DEFAULT_ORDER)
            .chain(&self.extensions)
        {
            if self.is_offered(*view) && !views.contains(view) {
                views.push(*view);
            }
        }
        views
    }

    /// The views the rail shows, in order.
    pub(crate) fn shown(&self) -> Vec<SidebarPane> {
        self.arranged()
            .into_iter()
            .filter(|view| !self.is_hidden(*view))
            .collect()
    }

    /// Whether `view` is put away.
    pub(crate) fn is_hidden(&self, view: SidebarPane) -> bool {
        self.hidden.contains(&view)
    }

    /// Shows `view` if it is put away and puts it away if it is shown; whether that was done.
    /// The last view on the rail cannot be put away, for a rail without any is no way to find
    /// the others.
    pub(crate) fn toggle(&mut self, view: SidebarPane) -> bool {
        if self.is_hidden(view) {
            self.hidden.retain(|hidden| *hidden != view);
            return true;
        }
        if self.shown().iter().all(|shown| *shown == view) {
            return false;
        }
        self.hidden.push(view);
        true
    }

    /// The view the rail falls back to when `view` is put away: the one after it, or the one
    /// before when it was the last.
    pub(crate) fn neighbour(&self, view: SidebarPane) -> Option<SidebarPane> {
        let shown = self.shown();
        let at = shown.iter().position(|shown| *shown == view)?;
        shown
            .get(at + 1)
            .or_else(|| at.checked_sub(1).and_then(|before| shown.get(before)))
            .copied()
    }

    /// Takes `view` to where `onto` is, the others making room: dragged down it lands after
    /// `onto`, dragged up before it, as in the list the user sees. Whether anything moved.
    pub(crate) fn move_onto(&mut self, view: SidebarPane, onto: SidebarPane) -> bool {
        let mut views = self.arranged();
        let (Some(from), Some(to)) = (
            views.iter().position(|v| *v == view),
            views.iter().position(|v| *v == onto),
        ) else {
            return false;
        };
        if from == to {
            return false;
        }
        views.remove(from);
        views.insert(to, view);
        self.order = if views == self.defaults() {
            Vec::new()
        } else {
            views
        };
        true
    }

    /// The views in the order they come in until the user arranges them.
    fn defaults(&self) -> Vec<SidebarPane> {
        DEFAULT_ORDER
            .iter()
            .chain(&self.extensions)
            .copied()
            .collect()
    }

    /// Back to every view shown in the default order.
    pub(crate) fn reset(&mut self) {
        *self = Self {
            extensions: std::mem::take(&mut self.extensions),
            ..Self::default()
        };
    }

    /// The preferences with what a hand-edited file can get wrong put right: repeats go, and
    /// at least one view stays on the rail.
    pub(crate) fn sanitized(mut self) -> Self {
        dedup(&mut self.hidden);
        dedup(&mut self.order);
        if self.shown().is_empty() {
            self.hidden.clear();
        }
        self
    }
}

fn dedup(views: &mut Vec<SidebarPane>) {
    let mut seen = Vec::with_capacity(views.len());
    views.retain(|view| {
        let first = !seen.contains(view);
        seen.push(*view);
        first
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use SidebarPane::{Bookmarks, Debug, Explorer, Requests, Scratchpad, Search, SourceControl};

    #[test]
    fn every_view_is_shown_in_the_default_order_at_first() {
        let prefs = ViewPrefs::default();
        assert!(prefs.is_default());
        assert_eq!(prefs.shown(), DEFAULT_ORDER);
    }

    #[test]
    fn a_view_is_put_away_and_brought_back() {
        let mut prefs = ViewPrefs::default();
        assert!(prefs.toggle(Debug));
        assert!(prefs.is_hidden(Debug));
        assert!(!prefs.shown().contains(&Debug));
        assert!(prefs.toggle(Debug));
        assert!(prefs.is_default());
    }

    #[test]
    fn the_last_view_cannot_be_put_away() {
        let mut prefs = ViewPrefs::default();
        for view in DEFAULT_ORDER.into_iter().filter(|view| *view != Search) {
            assert!(prefs.toggle(view));
        }
        assert_eq!(prefs.shown(), [Search]);
        assert!(!prefs.toggle(Search));
        assert_eq!(prefs.shown(), [Search]);
        // Another one back first, and it can go.
        assert!(prefs.toggle(Explorer));
        assert!(prefs.toggle(Search));
        assert_eq!(prefs.shown(), [Explorer]);
    }

    #[test]
    fn a_hidden_view_falls_back_to_the_next_then_the_previous() {
        let mut prefs = ViewPrefs::default();
        assert_eq!(prefs.neighbour(Search), Some(SourceControl));
        assert_eq!(prefs.neighbour(Scratchpad), Some(SidebarPane::Remote));
        assert_eq!(
            prefs.neighbour(SidebarPane::Remote),
            Some(SidebarPane::Extensions)
        );
        assert_eq!(
            prefs.neighbour(SidebarPane::Extensions),
            Some(SidebarPane::Remote)
        );
        prefs.toggle(SourceControl);
        assert_eq!(prefs.neighbour(Search), Some(SidebarPane::Testing));
        // A view that is not on the rail has none.
        assert_eq!(prefs.neighbour(SourceControl), None);
    }

    #[test]
    fn dragging_a_view_down_puts_it_after_the_target_and_up_before() {
        let mut prefs = ViewPrefs::default();
        assert!(prefs.move_onto(Explorer, SourceControl));
        assert_eq!(&prefs.shown()[..3], [Search, SourceControl, Explorer]);
        assert!(prefs.move_onto(Scratchpad, Search));
        assert_eq!(&prefs.shown()[..2], [Scratchpad, Search]);
        assert!(!prefs.move_onto(Search, Search));
    }

    #[test]
    fn put_back_in_the_default_order_the_arrangement_is_forgotten() {
        let mut prefs = ViewPrefs::default();
        prefs.move_onto(Explorer, Search);
        assert!(!prefs.is_default());
        prefs.move_onto(Explorer, Search);
        assert!(prefs.is_default());
    }

    #[test]
    fn views_added_later_join_the_end_of_an_older_arrangement() {
        let prefs = ViewPrefs {
            hidden: Vec::new(),
            order: vec![Scratchpad, Explorer],
            extensions: Vec::new(),
        };
        let arranged = prefs.arranged();
        assert_eq!(&arranged[..2], [Scratchpad, Explorer]);
        assert_eq!(arranged.len(), DEFAULT_ORDER.len());
        assert_eq!(
            arranged[2..],
            [
                Search,
                SourceControl,
                SidebarPane::Testing,
                Debug,
                Requests,
                Bookmarks,
                SidebarPane::Remote,
                SidebarPane::Extensions
            ]
        );
    }

    #[test]
    fn views_of_extensions_follow_the_built_in_ones_while_they_are_there() {
        let id = ViewId::new("acme.notes.main");
        let view = SidebarPane::ExtensionView(id);
        let mut prefs = ViewPrefs::default();
        prefs.set_extension_views([id]);
        assert!(prefs.is_default());
        assert_eq!(prefs.shown().last(), Some(&view));
        assert_eq!(prefs.shown().len(), DEFAULT_ORDER.len() + 1);

        // Arranged like any other view.
        assert!(prefs.move_onto(view, Explorer));
        assert_eq!(prefs.shown()[0], view);

        // Without its extension the view leaves the rail; the user's choice waits for it.
        prefs.set_extension_views([]);
        assert_eq!(prefs.shown(), DEFAULT_ORDER);
        prefs.set_extension_views([id]);
        assert_eq!(prefs.shown()[0], view);
        prefs.reset();
        assert!(prefs.is_default());
        assert_eq!(prefs.shown().last(), Some(&view));
    }

    #[test]
    fn reset_restores_every_view_in_the_default_order() {
        let mut prefs = ViewPrefs::default();
        prefs.toggle(Debug);
        prefs.move_onto(Bookmarks, Explorer);
        prefs.reset();
        assert!(prefs.is_default());
    }

    #[test]
    fn a_damaged_file_cannot_leave_the_rail_empty_or_repeat_views() {
        let all_hidden = ViewPrefs {
            hidden: DEFAULT_ORDER.to_vec(),
            order: vec![Search, Search],
            extensions: Vec::new(),
        }
        .sanitized();
        assert_eq!(all_hidden.hidden, Vec::<SidebarPane>::new());
        assert_eq!(all_hidden.order, [Search]);
        let repeated = ViewPrefs {
            hidden: vec![Debug, Debug],
            order: Vec::new(),
            extensions: Vec::new(),
        }
        .sanitized();
        assert_eq!(repeated.hidden, [Debug]);
    }

    #[test]
    fn the_choice_is_written_as_names_and_nothing_when_unchanged() {
        let mut prefs = ViewPrefs::default();
        prefs.toggle(Debug);
        let json = serde_json::to_string(&prefs).expect("serializes");
        assert_eq!(json, r#"{"hidden":["debug"],"order":[]}"#);
        assert_eq!(
            serde_json::from_str::<ViewPrefs>(&json).expect("parses"),
            prefs
        );
        assert_eq!(
            serde_json::from_str::<ViewPrefs>("{}").expect("parses"),
            ViewPrefs::default()
        );
    }
}
