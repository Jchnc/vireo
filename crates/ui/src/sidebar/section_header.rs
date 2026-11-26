//! The header over a section of a view.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::form::IconButton;
use crate::list::{CountBadge, Disclosure, ListRow};
use crate::zoom::zoomed;

/// Size of the title of a section: a little below the rows under it, so that the weight, not
/// the size, tells it apart.
const TITLE_SIZE: f32 = 12.0;

/// How much of the text color the title keeps: calmer than the rows, never faint.
const TITLE_STRENGTH: f32 = 0.82;

type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The header of a section: its name in sentence case, a count, buttons that show under the
/// pointer, and a chevron that folds the section away.
///
/// ```ignore
/// SectionHeader::new(("scm-header", index), "Staged changes")
///     .open(!collapsed)
///     .count(files.len())
///     .actions([unstage_all])
///     .on_toggle(cx.listener(move |this, _, _, cx| this.toggle(section, cx)))
/// ```
///
/// Every view draws its sections with this, so a sidebar reads the same wherever it is:
/// the same size, weight and chevron, the count at the end and the buttons in its place while
/// the pointer is on the header. Without [`open`](Self::open) the header has no chevron and
/// does not react, which is right for a heading over a group that cannot fold, such as a day.
#[derive(IntoElement)]
pub struct SectionHeader {
    id: ElementId,
    title: SharedString,
    open: Option<bool>,
    icon: Option<Icon>,
    count: usize,
    detail: Option<AnyElement>,
    actions: Vec<IconButton>,
    on_toggle: Option<Handler>,
}

impl SectionHeader {
    /// A header called `title`; `id` must be unique among the rows of a window.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            open: None,
            icon: None,
            count: 0,
            detail: None,
            actions: Vec::new(),
            on_toggle: None,
        }
    }

    /// Makes the header fold its section, which is `open` or not.
    #[must_use]
    pub fn open(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    /// An icon before the title, for a header that names a place such as a folder.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// How many rows the section holds, drawn at the end of the header. Nothing is drawn for
    /// none.
    #[must_use]
    pub fn count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    /// Muted text after the title that is cut off first, such as where a folder is.
    #[must_use]
    pub fn detail(mut self, detail: impl IntoElement) -> Self {
        self.detail = Some(detail.into_any_element());
        self
    }

    /// Buttons that act on the whole section and show while the pointer is on the header.
    #[must_use]
    pub fn actions(mut self, actions: impl IntoIterator<Item = IconButton>) -> Self {
        self.actions.extend(actions);
        self
    }

    /// Runs `handler` when the header is clicked, which folds or opens the section.
    #[must_use]
    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// The header as a row, for a caller that gives it more than the header does, such as a
    /// menu or a drag.
    pub fn row(self, cx: &App) -> ListRow {
        let theme = cx.theme();
        let title = div()
            .text_size(zoomed(TITLE_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.foreground.opacity(TITLE_STRENGTH))
            .child(self.title);
        let row = ListRow::new(self.id)
            .w_full()
            .label(title)
            .actions(self.actions)
            .when_some(self.icon, ListRow::icon)
            .when_some(self.detail, ListRow::detail)
            .when(self.count > 0, |row| {
                row.trailing(CountBadge::new(self.count).quiet())
            })
            .when_some(self.on_toggle, |row, handler| {
                row.on_click(move |event, window, cx| handler(event, window, cx))
            });
        match self.open {
            Some(true) => row.disclosure(Disclosure::Expanded),
            Some(false) => row.disclosure(Disclosure::Collapsed),
            None => row.passive(),
        }
    }
}

impl RenderOnce for SectionHeader {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.row(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_folds_only_when_told_whether_it_is_open() {
        assert_eq!(SectionHeader::new("a", "Today").open, None);
        assert_eq!(
            SectionHeader::new("a", "Staged").open(true).open,
            Some(true)
        );
        assert_eq!(
            SectionHeader::new("a", "Staged").open(false).open,
            Some(false)
        );
    }

    #[test]
    fn a_header_without_rows_draws_no_count() {
        assert_eq!(SectionHeader::new("a", "Changes").count(0).count, 0);
        assert_eq!(SectionHeader::new("a", "Changes").count(3).count, 3);
    }
}
