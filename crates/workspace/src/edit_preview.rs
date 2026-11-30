//! The dialog that shows what a workspace edit of an extension will change, file by file and
//! line by line, before the person lets it.

use std::cell::RefCell;
use std::rc::Rc;

use futures::channel::oneshot;
use vireo_ui::confirm::Kind;
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};
use vireo_ui::surface;
use vireo_ui::zoom::zoomed;
use vireo_ui::{SCROLLBAR_GUTTER, popup_scrollbar};

use crate::edit_plan::Hunk;

/// Width of the card.
const WIDTH: f32 = 680.0;

/// Padding around the text, and between it and the card's edge.
const INSET: f32 = 22.0;

/// Height from which the list of changes scrolls.
const LIST_MAX_HEIGHT: f32 = 380.0;

/// Most lines of one hunk the preview draws before it says how many more there are.
const MAX_HUNK_LINES: usize = 12;

/// What a file of the edit comes to, for the preview.
pub(crate) struct FilePreview {
    /// The name the file is listed under.
    pub name: SharedString,
    /// The folder it is in, shown quietly after the name.
    pub folder: SharedString,
    /// What it changes.
    pub hunks: Vec<Hunk>,
}

/// What the dialog asks and shows.
pub(crate) struct Preview {
    pub title: SharedString,
    pub files: Vec<FilePreview>,
    /// Files the edit cannot be applied to, with why.
    pub skipped: Vec<(SharedString, SharedString)>,
}

/// Shows `preview` in a card over the window. The task resolves with whether the person chose
/// to apply the changes; leaving it any other way, or closing the window, declines.
pub(crate) fn confirm_edit(window: &mut Window, cx: &mut App, preview: Preview) -> Task<bool> {
    let (sender, receiver) = oneshot::channel();
    let pending = Rc::new(RefCell::new(Some(sender)));
    let body = cx.new(|cx| Body::new(preview, pending.clone(), cx));
    let (on_ok, on_cancel) = (
        {
            let pending = pending.clone();
            move |_: &_, _: &mut Window, _: &mut App| answer(&pending, true)
        },
        {
            let pending = pending.clone();
            move |_: &_, _: &mut Window, _: &mut App| answer(&pending, false)
        },
    );
    let first_frame = Rc::new(RefCell::new(true));
    window.open_dialog(cx, {
        let body = body.clone();
        move |dialog, window, cx| {
            if first_frame.replace(false) {
                let apply = body.read(cx).apply_focus.clone();
                apply.focus(window, cx);
            }
            let body = body.clone();
            surface::card(dialog, WIDTH, cx)
                .on_ok(on_ok.clone())
                .on_cancel(on_cancel.clone())
                .content(move |content, _, _| content.child(body.clone()))
        }
    });
    cx.spawn(async move |_| receiver.await.unwrap_or(false))
}

/// Delivers the answer once, whichever button or key comes first; whether it was the first.
fn answer(pending: &RefCell<Option<oneshot::Sender<bool>>>, accepted: bool) -> bool {
    let Some(sender) = pending.borrow_mut().take() else {
        return false;
    };
    let _ = sender.send(accepted);
    true
}

struct Body {
    preview: Preview,
    pending: Rc<RefCell<Option<oneshot::Sender<bool>>>>,
    apply_focus: FocusHandle,
    cancel_focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Body {
    fn new(
        preview: Preview,
        pending: Rc<RefCell<Option<oneshot::Sender<bool>>>>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            preview,
            pending,
            apply_focus: cx.focus_handle().tab_stop(true),
            cancel_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    fn choose(&self, accepted: bool, window: &mut Window, cx: &mut App) {
        if answer(&self.pending, accepted) {
            window.close_dialog(cx);
        }
    }

    /// The numbers under the title: how many lines change in how many files.
    fn summary(&self) -> String {
        let changed: usize = self
            .preview
            .files
            .iter()
            .flat_map(|file| &file.hunks)
            .map(|hunk| hunk.removed.len().max(hunk.added.len()))
            .sum();
        let files = self.preview.files.len();
        format!(
            "{changed} {} in {files} {}.",
            if changed == 1 { "line" } else { "lines" },
            if files == 1 { "file" } else { "files" },
        )
    }

    fn file(index: usize, file: &FilePreview, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let (added, removed) = file.hunks.iter().fold((0, 0), |(a, r), hunk| {
            (a + hunk.added.len(), r + hunk.removed.len())
        });
        v_flex()
            .id(("edit-file", index))
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(IconName::File)
                            .size(zoomed(14.0))
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(zoomed(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(file.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(zoomed(12.0))
                            .text_color(theme.muted_foreground)
                            .child(file.folder.clone()),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .text_size(zoomed(12.0))
                            .child(div().text_color(theme.success).child(format!("+{added}")))
                            .child(
                                div()
                                    .text_color(theme.danger)
                                    .child(format!("\u{2212}{removed}")),
                            ),
                    ),
            )
            .children(file.hunks.iter().map(|hunk| hunk_rows(hunk, cx)))
            .into_any_element()
    }
}

/// The lines of a hunk: those that go, then those that come, with their numbers.
fn hunk_rows(hunk: &Hunk, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let row = |number: Option<usize>, sign: &'static str, text: &str, tint, color| {
        h_flex()
            .gap_2()
            .px_2()
            .bg(tint)
            .font_family(theme.mono_font_family.clone())
            .text_size(zoomed(12.0))
            .line_height(zoomed(19.0))
            .child(
                div()
                    .flex_none()
                    .w(zoomed(32.0))
                    .text_right()
                    .text_color(theme.muted_foreground)
                    .child(number.map(|number| number.to_string()).unwrap_or_default()),
            )
            .child(
                div()
                    .flex_none()
                    .w(zoomed(8.0))
                    .text_color(color)
                    .child(sign),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(theme.foreground)
                    .child(text.to_owned()),
            )
    };
    let (danger, success) = (theme.danger, theme.success);
    let shown = |lines: &[String]| lines.len().min(MAX_HUNK_LINES);
    v_flex()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .py_0p5()
        .children(
            hunk.removed
                .iter()
                .take(shown(&hunk.removed))
                .enumerate()
                .map(|(at, text)| {
                    row(
                        Some(hunk.line + at),
                        "\u{2212}",
                        text,
                        danger.opacity(0.10),
                        danger,
                    )
                }),
        )
        .children(
            hunk.added
                .iter()
                .take(shown(&hunk.added))
                .map(|text| row(None, "+", text, success.opacity(0.10), success)),
        )
        .when(
            hunk.removed.len().max(hunk.added.len()) > MAX_HUNK_LINES,
            |el| {
                el.child(
                    div()
                        .px_2()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .child("\u{2026} more lines"),
                )
            },
        )
        .into_any_element()
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let files = self
            .preview
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| Self::file(index, file, cx))
            .collect::<Vec<_>>();
        let skipped = self.preview.skipped.clone();
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .items_start()
                    .gap_4()
                    .px(zoomed(INSET))
                    .pt(zoomed(INSET))
                    .pb(zoomed(INSET - 4.0))
                    .child(Kind::Info.badge(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(zoomed(15.0))
                                    .line_height(zoomed(22.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(self.preview.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(zoomed(13.0))
                                    .text_color(theme.muted_foreground)
                                    .child(self.summary()),
                            )
                            .child(
                                div()
                                    .relative()
                                    .mt_3()
                                    .rounded(theme.radius)
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(theme.foreground.opacity(0.03))
                                    .child(
                                        v_flex()
                                            .id("edit-preview-files")
                                            .max_h(zoomed(LIST_MAX_HEIGHT))
                                            .overflow_y_scroll()
                                            .track_scroll(&self.scroll)
                                            .pl_2p5()
                                            .pr(SCROLLBAR_GUTTER)
                                            .py_2()
                                            .gap_3()
                                            .children(files)
                                            .children(skipped.into_iter().map(|(name, why)| {
                                                div()
                                                    .text_size(zoomed(12.0))
                                                    .text_color(theme.warning)
                                                    .child(format!("{name} is left out: {why}"))
                                            })),
                                    )
                                    .child(popup_scrollbar("edit-preview-bar", &self.scroll)),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .px(zoomed(INSET))
                    .py_3p5()
                    .gap_2()
                    .justify_end()
                    .border_t_1()
                    .border_color(theme.border)
                    .bg(theme.foreground.opacity(0.035))
                    .rounded_b(theme.radius_lg)
                    .child(
                        Button::new("edit-preview-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .size(FieldSize::Large)
                            .focus_handle(&self.cancel_focus)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose(false, window, cx);
                            })),
                    )
                    .child(
                        Button::new("edit-preview-apply", "Apply")
                            .kind(ButtonKind::Primary)
                            .size(FieldSize::Large)
                            .focus_handle(&self.apply_focus)
                            .focus_shown(true)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.choose(true, window, cx);
                            })),
                    ),
            )
    }
}
