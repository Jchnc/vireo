//! The recent projects of the welcome page: the one opened last, set larger, the pinned ones
//! under it, and the rest folded into a section that opens when it is asked for.
//!
//! A project is its initial in a soft square, its name with the color of its window and its
//! branch, the shortened path below, and at the end when it was opened, which gives way to a
//! buttons under the pointer to open it in a new window, pin it and remove it. The end has a place of its own that the text
//! never reaches into, so the buttons cover nothing. A thin bar of the accent marks the row
//! the pointer or the keyboard is on. What is divided where is decided in [`plan`], which also
//! says where the keyboard can stop.

pub(super) mod plan;

use std::path::PathBuf;

use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, div,
};
use vireo_ui::reveal::Reveal;
use vireo_ui::zoom::{crisp, zoomed};

use self::plan::{Plan, Stop, more_label};
use super::text::{display_path, relative_time};
use crate::accent::is_dark;
use crate::workspace::Workspace;
use crate::workspace::recent::Folder;

/// Height of the row of the lead project, and of the others.
const LEAD_HEIGHT: f32 = 68.0;
const ROW_HEIGHT: f32 = 46.0;
/// Height of the header of the folded section.
const MORE_HEIGHT: f32 = 30.0;
/// Space between the rows.
const GAP: f32 = 2.0;
/// Below this width the rows give up the time at their end.
const NARROW: f32 = 420.0;
/// What a row spends on everything but its text, which the path is cut to fit.
const ROW_CHROME: f32 = 200.0;
/// Width of an average character of a path.
const CHARACTER: f32 = 6.8;

/// How big a row is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Lead,
    Plain,
}

impl Size {
    fn height(self) -> f32 {
        match self {
            Self::Lead => LEAD_HEIGHT,
            Self::Plain => ROW_HEIGHT,
        }
    }

    fn monogram(self) -> f32 {
        match self {
            Self::Lead => 40.0,
            Self::Plain => 30.0,
        }
    }

    fn name(self) -> f32 {
        match self {
            Self::Lead => 15.0,
            Self::Plain => 13.5,
        }
    }
}

/// The texts of a row that depend on the clock and the home folder.
struct Words {
    path: String,
    when: Option<String>,
}

/// The list of recent projects, drawn for a page `width` pixels wide at zoom 1.
///
/// ```ignore
/// RecentProjects::new(self.recent.folders(), 560.0, now(), home)
///     .selected(self.welcome.selected)
///     .open(self.welcome.more_open)
///     .render(cx)
/// ```
pub(super) struct RecentProjects<'a> {
    folders: &'a [Folder],
    plan: Plan,
    width: f32,
    now: u64,
    home: Option<PathBuf>,
    selected: Option<Stop>,
    open: bool,
}

impl<'a> RecentProjects<'a> {
    /// The list of `folders`, which are in the order the recent list keeps; `now` is the clock
    /// the times are told from and `home` is written `~` in the paths.
    pub(super) fn new(folders: &'a [Folder], width: f32, now: u64, home: Option<PathBuf>) -> Self {
        Self {
            plan: Plan::of(folders),
            folders,
            width,
            now,
            home,
            selected: None,
            open: false,
        }
    }

    /// Marks the stop the keyboard is on.
    #[must_use]
    pub(super) fn selected(mut self, selected: Option<Stop>) -> Self {
        self.selected = selected;
        self
    }

    /// Whether the section of older projects is open.
    #[must_use]
    pub(super) fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The projects, or a word on where they will be when there are none yet.
    pub(super) fn render(self, cx: &mut Context<Workspace>) -> AnyElement {
        let body = if self.folders.is_empty() {
            empty(cx)
        } else {
            self.render_projects(cx)
        };
        v_flex()
            .w_full()
            .gap(zoomed(10.0))
            .child(heading(cx))
            .child(body)
            .into_any_element()
    }

    fn render_projects(&self, cx: &mut Context<Workspace>) -> AnyElement {
        let rows: Vec<AnyElement> = self
            .plan
            .shown()
            .map(|at| {
                let size = if Some(at) == self.plan.lead {
                    Size::Lead
                } else {
                    Size::Plain
                };
                self.row(at, size, cx)
            })
            .collect();
        let older: Vec<AnyElement> = self
            .plan
            .older
            .iter()
            .map(|at| self.row(*at, Size::Plain, cx))
            .collect();
        v_flex()
            .gap(zoomed(GAP))
            .children(rows)
            .when(self.plan.has_more(), |list| {
                let count = f32::from(u16::try_from(older.len()).unwrap_or(u16::MAX));
                let height = count * (ROW_HEIGHT + GAP);
                list.child(self.more_header(older.len(), cx)).child(
                    Reveal::new("recent-older", self.open, height)
                        .child(v_flex().gap(zoomed(GAP)).children(older)),
                )
            })
            .into_any_element()
    }

    /// The words of the row of the project at `at`.
    fn words(&self, folder: &Folder) -> Words {
        let narrow = self.width < NARROW;
        Words {
            path: display_path(&folder.path, self.home.as_deref(), path_budget(self.width)),
            when: folder
                .opened
                .filter(|_| !narrow)
                .map(|at| relative_time(self.now, at)),
        }
    }

    /// The row of the project at `at`.
    fn row(&self, at: usize, size: Size, cx: &mut Context<Workspace>) -> AnyElement {
        let folder = &self.folders[at];
        let selected = self.selected == Some(Stop::Project(at));
        let theme = cx.theme();
        let (hover, active, radius, border) = (
            theme.list_hover,
            theme.list_active,
            theme.radius_lg,
            theme.border,
        );
        let group = SharedString::from(format!("recent-{at}"));
        let open = folder.path.clone();
        let words = self.words(folder);
        div()
            .id(("recent", at))
            .group(group.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(crisp(size.height()))
            .px_3()
            .rounded(radius)
            .cursor_pointer()
            .when(size == Size::Lead, |row| {
                row.border_1().border_color(border.opacity(0.8))
            })
            .when(selected, |row| row.bg(active))
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // Ctrl (Cmd on macOS) with the click keeps this window as it is.
                if event.modifiers().secondary(cx) {
                    this.open_folder_in_new_window_at(&open, window, cx);
                } else {
                    this.open_chosen_folder(&open, window, cx);
                }
            }))
            .child(marker(size.height(), selected, &group, cx))
            .child(monogram(folder, size, cx))
            .child(labels(folder, &words, size, cx))
            .child(end(
                folder,
                words.when,
                (at, selected, self.width < NARROW),
                &group,
                cx,
            ))
            .into_any_element()
    }

    /// The header that opens and closes the older projects.
    fn more_header(&self, count: usize, cx: &mut Context<Workspace>) -> AnyElement {
        let theme = cx.theme();
        let (hover, active, muted, foreground, radius) = (
            theme.list_hover,
            theme.list_active,
            theme.muted_foreground,
            theme.foreground,
            theme.radius,
        );
        let selected = self.selected == Some(Stop::More);
        let group = SharedString::from("recent-more");
        div()
            .id("recent-more")
            .group(group.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(crisp(MORE_HEIGHT))
            .px_3()
            .rounded(radius)
            .cursor_pointer()
            .text_size(zoomed(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .when(selected, |row| row.bg(active))
            .hover(move |style| style.bg(hover).text_color(foreground))
            .active(move |style| style.bg(active))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_more_recent(cx)))
            .child(marker(MORE_HEIGHT, selected, &group, cx))
            .child(
                Icon::new(if self.open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .with_size(zoomed(14.0)),
            )
            .child(more_label(count))
            .into_any_element()
    }
}

/// How many characters of a path fit in a row of a page `width` wide.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to a small positive range first"
)]
fn path_budget(width: f32) -> usize {
    ((width - ROW_CHROME) / CHARACTER).clamp(14.0, 70.0) as usize
}

/// The title of the list.
fn heading(cx: &Context<Workspace>) -> impl IntoElement + use<> {
    div()
        .px_3()
        .text_size(zoomed(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child("Recent")
}

/// What stands in place of the list on a first run.
fn empty(cx: &Context<Workspace>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .items_center()
        .gap(zoomed(6.0))
        .py(zoomed(14.0))
        .text_color(muted)
        .child(Icon::new(IconName::FolderClock).with_size(zoomed(20.0)))
        .child(
            div()
                .text_size(zoomed(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().foreground.opacity(0.8))
                .child("No recent projects yet"),
        )
        .child(
            div()
                .text_size(zoomed(12.0))
                .child("The folders you open will be listed here."),
        )
        .into_any_element()
}

/// The thin bar of the accent at the start of the row the pointer or the keyboard is on.
fn marker(height: f32, selected: bool, group: &SharedString, cx: &Context<Workspace>) -> Div {
    div()
        .absolute()
        .left(zoomed(3.0))
        .top(zoomed((height - 18.0) / 2.0))
        .h(zoomed(18.0))
        .w(zoomed(2.0))
        .rounded_full()
        .bg(cx.theme().primary)
        .when(!selected, Styled::invisible)
        .group_hover(group.clone(), Styled::visible)
}

/// The name of the folder, or its whole path when it has none, as in `C:\`; that of a
/// workspace is its file's, without the extension.
fn name_of(folder: &Folder) -> String {
    if folder.is_workspace() {
        return crate::workspace_file::name_of(&folder.path);
    }
    folder.path.file_name().map_or_else(
        || folder.path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The letter a folder is known by: the first of its name, in capitals.
fn initial(name: &str) -> String {
    name.chars()
        .find(|letter| letter.is_alphanumeric())
        .map_or_else(
            || "·".to_owned(),
            |letter| letter.to_uppercase().to_string(),
        )
}

/// The initial of the folder in a soft square, in the accent once pinned; a workspace has
/// the layers glyph in place of one.
fn monogram(folder: &Folder, size: Size, cx: &Context<Workspace>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (fill, ink) = if folder.pinned {
        (theme.primary.opacity(0.15), theme.primary)
    } else {
        (theme.foreground.opacity(0.06), theme.muted_foreground)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(zoomed(size.monogram()))
        .rounded(theme.radius_lg)
        .bg(fill)
        .text_color(ink)
        .text_size(zoomed(size.name() + 1.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(if folder.is_workspace() {
            Icon::new(IconName::Layers)
                .with_size(zoomed(size.monogram() / 2.0))
                .into_any_element()
        } else {
            initial(&name_of(folder)).into_any_element()
        })
}

/// The name with its branch, and the path under it.
fn labels(
    folder: &Folder,
    words: &Words,
    size: Size,
    cx: &Context<Workspace>,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    // A folder says which branch it is on, a workspace that it is one.
    let pill = |icon: IconName, text: String| {
        h_flex()
            .min_w_0()
            .overflow_hidden()
            .max_w(zoomed(150.0))
            .items_center()
            .gap_1()
            .text_size(zoomed(11.5))
            .text_color(muted)
            .child(Icon::new(icon).with_size(zoomed(11.0)).flex_none())
            .child(div().min_w_0().truncate().child(text))
    };
    // The color the folder's window wears, as a dot after its name.
    let dot = folder
        .accent
        .map(|accent| vireo_ui::swatch::dot(7.0, accent.color(is_dark(cx))));
    let hint = if folder.is_workspace() {
        Some(pill(IconName::Layers, "Workspace".to_owned()))
    } else {
        folder
            .branch
            .clone()
            .map(|branch| pill(IconName::GitBranch, branch))
    };
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(zoomed(2.0))
        .child(
            // The name keeps its room, up to the row's, and the branch gives way to it: a narrow
            // row cuts the branch off before the name.
            h_flex()
                .items_center()
                .gap_2p5()
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .flex_none()
                        .max_w_full()
                        .text_size(zoomed(size.name()))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(name_of(folder)),
                )
                .children(dot)
                .children(hint),
        )
        .child(
            div()
                .text_size(zoomed(12.0))
                .text_color(muted.opacity(0.85))
                .truncate()
                .child(words.path.clone()),
        )
}

/// A slot at the end of the row that holds one of the two things it shows.
fn slot() -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .flex()
        .items_center()
        .justify_end()
}

/// At rest the end shows when the folder was opened; under the pointer, or on
/// the folder the keyboard is on, it shows what can be done with it. The row keeps the width
/// of the wider of the two for it, so that neither reaches into the text.
fn end(
    folder: &Folder,
    when: Option<String>,
    (at, selected, narrow): (usize, bool, bool),
    group: &SharedString,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (muted, primary) = (theme.muted_foreground, theme.primary);
    let pinned = folder.pinned;
    let (pin_path, forget_path, window_path): (PathBuf, PathBuf, PathBuf) = (
        folder.path.clone(),
        folder.path.clone(),
        folder.path.clone(),
    );
    let at_rest = slot()
        .gap_1p5()
        .when(selected, Styled::invisible)
        .group_hover(group.clone(), Styled::invisible)
        .when(pinned, |el| {
            el.child(
                Icon::new(IconName::Pin)
                    .with_size(zoomed(12.0))
                    .text_color(primary),
            )
        })
        .when_some(when, |el, when| {
            el.child(
                div()
                    .whitespace_nowrap()
                    .text_size(zoomed(11.5))
                    .text_color(muted.opacity(0.85))
                    .child(when),
            )
        });
    let pin = IconButton::new(
        ("recent-pin", at),
        if pinned {
            IconName::PinOff
        } else {
            IconName::Pin
        },
    )
    .row()
    .tooltip(if pinned { "Unpin" } else { "Pin to the top" })
    .on_click(cx.listener(move |this, _, _, cx| {
        // The row under the button must not take the click as its own.
        cx.stop_propagation();
        this.pin_recent_folder(&pin_path, !pinned, cx);
    }));
    let new_window = IconButton::new(("recent-new-window", at), IconName::AppWindow)
        .row()
        .tooltip("Open in a new window")
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.open_folder_in_new_window_at(&window_path, window, cx);
        }));
    let forget = IconButton::new(("recent-forget", at), IconName::X)
        .row()
        .tooltip("Remove from the list")
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.forget_recent_folder(&forget_path, cx);
        }));
    let buttons = slot()
        .gap_1()
        .when(!selected, Styled::invisible)
        .group_hover(group.clone(), Styled::visible)
        .child(new_window)
        .child(pin)
        .child(forget);
    div()
        .relative()
        .flex_none()
        .h_full()
        .w(zoomed(if narrow { 84.0 } else { 132.0 }))
        .child(at_rest)
        .child(buttons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_known_by_the_first_letter_of_its_name() {
        assert_eq!(initial("vireo"), "V");
        assert_eq!(initial("Api"), "A");
        assert_eq!(initial(".config"), "C");
        assert_eq!(initial("2048"), "2");
    }

    #[test]
    fn a_name_without_letters_gets_a_dot() {
        assert_eq!(initial("__"), "·");
        assert_eq!(initial(""), "·");
    }

    #[test]
    fn the_path_of_a_folder_gets_what_the_row_leaves() {
        assert!(path_budget(300.0) < path_budget(560.0));
        assert_eq!(path_budget(100.0), 14);
        assert_eq!(path_budget(4000.0), 70);
    }
}
