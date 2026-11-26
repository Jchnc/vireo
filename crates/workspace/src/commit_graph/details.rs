//! The pane below the list: the selected commit in full, and the files it changed.

use std::ops::Range;
use std::path::Path;

use vireo_git::{Change, CommitInfo, FileChange, Person};
use vireo_ui::ScrollGutter as _;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    relative, uniform_list,
};
use vireo_ui::list::{CountBadge, ListRow, TabItem, TabShape};
use vireo_ui::loading::{Loading, Skeleton, SkeletonRows};
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::zoomed;

use super::resize::MAX_SHARE;
use super::{Base, CommitGraph, Details, Ready};
use crate::file_icons;
use crate::local_history::{ago, now_seconds};
use crate::scm_panel::letter_and_color;
use crate::view_state::COMMIT_DETAILS_HEIGHT;

/// Characters of a commit's id the header of the pane shows.
const SHORT_ID: usize = 7;
/// Width of the labels of the commit's facts.
const LABEL_WIDTH: f32 = 72.0;
/// Space the files take, of the width of the pane.
const FILES_SHARE: f32 = 0.46;

impl CommitGraph {
    /// The pane for the selected commit.
    pub(super) fn render_details(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _ = window;
        let theme = cx.theme();
        let (border, background) = (theme.border, theme.background);
        let body = match &self.details {
            Details::None => div().into_any_element(),
            Details::Loading => reading(),
            Details::Failed(error) => note(error, true, cx),
            Details::Ready(ready) => self.render_ready(ready, cx),
        };
        v_flex()
            .relative()
            .flex_none()
            .h(zoomed(self.details_height))
            .min_h(zoomed(*COMMIT_DETAILS_HEIGHT.start()))
            .max_h(relative(MAX_SHARE))
            .border_t_1()
            .border_color(border)
            .bg(background)
            .child(self.render_details_header(cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(self.details_edge(cx))
            .into_any_element()
    }

    /// The bar over the pane: which commit it is about, and the button that closes it.
    fn render_details_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, border, mono) = (
            theme.muted_foreground,
            theme.border,
            theme.mono_font_family.clone(),
        );
        // A commit the filter hides is not in the list, but the pane still has it.
        let title = match &self.details {
            Details::Ready(ready) => {
                let info = &ready.info;
                let subject = info.message.lines().next().unwrap_or_default();
                Some((
                    info.id.chars().take(SHORT_ID).collect::<String>(),
                    subject.to_owned(),
                ))
            }
            _ => self
                .selected_commit()
                .map(|commit| (commit.short_id.clone(), commit.subject.clone())),
        };
        h_flex()
            .flex_none()
            .h(zoomed(32.0))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border.opacity(0.6))
            .children(title.map(|(id, subject)| {
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .font_family(mono)
                            .text_size(zoomed(12.0))
                            .text_color(muted)
                            .child(id),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(zoomed(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(subject),
                    )
            }))
            .child(
                IconButton::new("commit-details-close", IconName::X)
                    .size(FieldSize::Small)
                    .tooltip("Close (Esc)")
                    .on_click(cx.listener(|this, _, _, cx| this.close_details(cx))),
            )
    }

    /// The commit's message and facts beside its files.
    fn render_ready(&self, ready: &Ready, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        h_flex()
            .size_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.render_facts(ready, cx)),
            )
            .child(
                v_flex()
                    .flex_none()
                    .w(relative(FILES_SHARE))
                    .h_full()
                    .border_l_1()
                    .border_color(border.opacity(0.6))
                    .child(Self::render_files_header(ready, cx))
                    .child(self.render_files(ready, cx)),
            )
            .into_any_element()
    }

    /// The message, the branches and tags at the commit, and who made it.
    fn render_facts(&self, ready: &Ready, cx: &mut Context<Self>) -> AnyElement {
        let foreground = cx.theme().foreground;
        let info = &ready.info;
        let (subject, body) = info
            .message
            .split_once('\n')
            .map_or((info.message.as_str(), ""), |(subject, body)| {
                (subject, body.trim())
            });
        let refs: Vec<AnyElement> = self
            .index
            .get(&info.id)
            .and_then(|&at| Some((at, self.commits.get(at)?)))
            .map(|(at, commit)| {
                let lane = self.lane_color_at(at, cx);
                commit
                    .refs
                    .iter()
                    .map(|reference| super::rows::badge(reference, lane, cx))
                    .collect()
            })
            .unwrap_or_default();
        v_flex()
            .size_full()
            .p_3()
            .gap_3()
            .scroll_gutter()
            .overflow_y_scrollbar()
            .id("commit-facts")
            .child(
                div()
                    .text_size(zoomed(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(subject.to_owned()),
            )
            .when(!body.is_empty(), |el| {
                el.child(
                    div()
                        .text_size(zoomed(12.5))
                        .text_color(foreground.opacity(0.85))
                        .child(body.to_owned()),
                )
            })
            .when(!refs.is_empty(), |el| {
                el.child(h_flex().flex_wrap().gap_1().children(refs))
            })
            .child(Self::render_who(info, cx))
            .into_any_element()
    }

    /// Who wrote the commit and who recorded it, when they differ, its id, and its parents.
    fn render_who(info: &CommitInfo, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, mono, link) = (
            theme.muted_foreground,
            theme.mono_font_family.clone(),
            theme.link,
        );
        let now = now_seconds();
        let committed_apart = info.committer.name != info.author.name
            || info.committer.email != info.author.email
            || info.committer.time != info.author.time;
        let id = info.id.clone();
        let id_fact = fact(
            "Commit",
            Tipped::new(
                "commit-full-id",
                Tip::new("Copy the hash"),
                div()
                    .id("commit-full-id")
                    .cursor_pointer()
                    .font_family(mono.clone())
                    .text_size(zoomed(12.0))
                    .child(info.id.clone())
                    .on_click(cx.listener(move |_, _, _, cx| Self::copy_hash(&id, cx))),
            ),
            muted,
        );
        let parents = (!info.parents.is_empty()).then(|| {
            let links = info.parents.iter().enumerate().map(|(at, parent)| {
                let target = parent.clone();
                div()
                    .id(("commit-parent", at))
                    .cursor_pointer()
                    .font_family(mono.clone())
                    .text_size(zoomed(12.0))
                    .text_color(link)
                    .hover(vireo_ui::gpui::Styled::underline)
                    .child(parent.chars().take(8).collect::<String>())
                    .on_click(cx.listener(move |this, _, _, cx| this.reveal(&target, cx)))
            });
            fact(
                if info.is_merge() { "Parents" } else { "Parent" },
                h_flex().gap_2().children(links),
                muted,
            )
        });
        v_flex()
            .gap_2()
            .child(person_fact("Author", &info.author, now, muted))
            .when(committed_apart, |el| {
                el.child(person_fact("Committer", &info.committer, now, muted))
            })
            .child(id_fact)
            .children(parents)
            .into_any_element()
    }

    /// The title of the list of files, and the choice of what they are compared with.
    fn render_files_header(ready: &Ready, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let pill = |id: &'static str, label: &'static str, base: Base| {
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(ready.base == base)
                .on_click(cx.listener(move |this, _, _, cx| this.compare(base, cx)))
        };
        h_flex()
            .flex_none()
            .h(zoomed(32.0))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border.opacity(0.6))
            .child(
                div()
                    .text_size(zoomed(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(muted)
                    .child("CHANGED FILES"),
            )
            .child(CountBadge::new(ready.files.len()))
            .child(div().flex_1())
            .child(pill("commit-base-parent", "Commit", Base::Parent))
            .child(pill("commit-base-tree", "Working tree", Base::WorkingTree))
    }

    /// The files, which open as a comparison when clicked.
    fn render_files(&self, ready: &Ready, cx: &mut Context<Self>) -> AnyElement {
        if ready.files.is_empty() {
            let text = match ready.base {
                Base::Parent => "This commit changes no files.",
                Base::WorkingTree => "The working tree matches this commit.",
            };
            return note(text, false, cx);
        }
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .scroll_gutter()
            .child(
                uniform_list(
                    "commit-files",
                    ready.files.len(),
                    cx.processor(|this, range: Range<usize>, _, cx| {
                        this.render_file_rows(range, cx)
                    }),
                )
                .track_scroll(&self.files_scroll)
                .size_full()
                .px_1(),
            )
            .vertical_scrollbar(&self.files_scroll)
            .into_any_element()
    }

    fn render_file_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Details::Ready(ready) = &self.details else {
            return Vec::new();
        };
        let theme = cx.theme().clone();
        range
            .filter_map(|index| {
                let change = ready.files.get(index)?.clone();
                Some(Self::render_file_row(
                    index,
                    &change,
                    &ready.workdir,
                    &theme,
                    cx,
                ))
            })
            .collect()
    }

    fn render_file_row(
        index: usize,
        change: &Change,
        workdir: &Path,
        theme: &vireo_ui::gpui::component::Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (letter, tone) = letter_and_color(&change.kind, theme);
        let name = change.path.file_name().map_or_else(
            || change.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let dir = change
            .path
            .parent()
            .and_then(|dir| dir.strip_prefix(workdir).ok())
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        // A file that is gone has nothing to open in the editor.
        let gone = change.kind == FileChange::Deleted;
        let opened = change.clone();
        ListRow::new(("commit-file", index))
            .w_full()
            .file_icon(file_icons::of_name(&name, IconName::FileText, cx))
            .label(
                div()
                    .when(gone, vireo_ui::gpui::Styled::line_through)
                    .child(name),
            )
            .detail(dir)
            .trailing(
                div()
                    .w(zoomed(12.0))
                    .text_size(zoomed(11.0))
                    .text_color(tone)
                    .child(letter),
            )
            .clickable(!gone)
            .when(!gone, |row| {
                row.on_click(cx.listener(move |this, _, _, cx| this.open_file(opened.clone(), cx)))
            })
            .into_any_element()
    }

    /// The color of the lane of the commit at `index`.
    pub(super) fn lane_color_at(&self, index: usize, cx: &Context<Self>) -> Hsla {
        let colors = Self::lane_colors(cx);
        let lane = self
            .lanes
            .borrow()
            .rows
            .get(index)
            .map_or(0, |row| usize::from(row.color % vireo_git::PALETTE));
        colors[lane]
    }
}

/// The line that tells who did something to the commit, and when.
fn person_fact(label: &'static str, who: &Person, now: u64, muted: Hsla) -> AnyElement {
    let age = ago(now, u64::try_from(who.time).unwrap_or(0));
    fact(
        label,
        div().child(format!("{} <{}>", who.name, who.email)).child(
            div()
                .text_color(muted)
                .text_size(zoomed(12.0))
                .child(format!("{} · {age}", who.date)),
        ),
        muted,
    )
}

/// A line of facts: its label, and the content beside it.
fn fact(label: &'static str, content: impl IntoElement, muted: Hsla) -> AnyElement {
    h_flex()
        .items_start()
        .gap_3()
        .text_size(zoomed(12.5))
        .child(
            div()
                .flex_none()
                .w(zoomed(LABEL_WIDTH))
                .text_color(muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(content))
        .into_any_element()
}

/// A commit being read: the lines of who and when, and the rows of its files.
fn reading() -> AnyElement {
    v_flex()
        .size_full()
        .gap_3()
        .p_3()
        .child(Loading::new("Reading the commit"))
        .child(
            v_flex()
                .gap_2()
                .child(Skeleton::new().w(relative(0.7)))
                .child(Skeleton::new().w(relative(0.45))),
        )
        .child(SkeletonRows::new(4).row_height(22.0))
        .into_any_element()
}

/// A line of text in the middle of the space the pane gives; red when it tells of a failure.
fn note(text: impl Into<SharedString>, failure: bool, cx: &Context<CommitGraph>) -> AnyElement {
    let theme = cx.theme();
    let color = if failure {
        theme.danger
    } else {
        theme.muted_foreground
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .text_size(zoomed(12.5))
        .text_color(color)
        .child(text.into())
        .into_any_element()
}
