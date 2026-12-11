//! The release notes of an update, in a card over the window: the notes the
//! feed carries, written in Markdown and drawn as the preview draws them.

use std::rc::Rc;
use std::sync::Arc;

use vireo_markdown::Document;
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, WindowExt as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, AppContext as _, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div,
};
use vireo_ui::surface;
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color, popup_scrollbar};
use vireo_update::Release;

use crate::markdown_preview::{Ctx, render_block};

/// Width of the card.
const WIDTH: f32 = 560.0;
/// Height from which the notes scroll.
const NOTES_MAX_HEIGHT: f32 = 380.0;
/// Space around the text, and between it and the card's edge.
const INSET: f32 = 22.0;
/// Side of the badge that carries the icon.
const BADGE: f32 = 38.0;
const BODY_SIZE: f32 = 13.0;

/// Shows the notes of `release` over the window.
pub(crate) fn show(release: &Release, window: &mut Window, cx: &mut App) {
    let body = cx.new(|_| Body::new(release));
    window.open_dialog(cx, move |dialog, _, cx| {
        let body = body.clone();
        surface::card(dialog, WIDTH, cx)
            .overlay_closable(true)
            .content(move |content, _, _| content.child(body.clone()))
    });
}

/// What the card holds.
struct Body {
    version: SharedString,
    date: Option<SharedString>,
    document: Arc<Document>,
    link: Option<SharedString>,
    scroll: ScrollHandle,
}

/// Whether `url` is the address of a web page. The release notes come from the update feed, which
/// is not signed, so anything else, such as a file or a program's own scheme, is not opened.
fn is_web_address(url: &str) -> bool {
    ["https://", "http://"].into_iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    })
}

impl Body {
    fn new(release: &Release) -> Self {
        let notes = if release.notes.trim().is_empty() {
            "This release has no notes."
        } else {
            release.notes.as_str()
        };
        Self {
            version: format!("Vireo {}", release.version).into(),
            date: release.date.clone().map(Into::into),
            document: Arc::new(vireo_markdown::parse(notes)),
            link: release
                .notes_url
                .clone()
                .filter(|url| is_web_address(url))
                .map(Into::into),
            scroll: ScrollHandle::new(),
        }
    }

    /// The icon on a tint of the accent.
    fn badge(cx: &App) -> impl IntoElement + use<> {
        let tone = Hsla::from(color(cx.vireo_theme().colors.accent));
        div()
            .flex_none()
            .size(zoomed(BADGE))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(tone.opacity(0.15))
            .border_1()
            .border_color(tone.opacity(0.34))
            .child(
                Icon::new(IconName::Download)
                    .size(zoomed(18.0))
                    .text_color(tone),
            )
    }

    /// The line under the version: the day it came out, when the feed says.
    fn subtitle(&self) -> SharedString {
        self.date.as_ref().map_or_else(
            || SharedString::from("Release notes"),
            |date| format!("Released {date}").into(),
        )
    }

    fn header(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        h_flex()
            .items_center()
            .gap_4()
            .px(zoomed(INSET))
            .pt(zoomed(INSET))
            .pb_3()
            .child(Self::badge(cx))
            .child(
                v_flex()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(zoomed(15.0))
                            .line_height(zoomed(22.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(self.version.clone()),
                    )
                    .child(
                        div()
                            .text_size(zoomed(12.5))
                            .line_height(zoomed(18.0))
                            .text_color(theme.muted_foreground)
                            .child(self.subtitle()),
                    ),
            )
    }

    fn notes(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let ctx = Ctx::new(
            cx,
            None,
            Rc::new(|url, _, cx| {
                if is_web_address(url) {
                    vireo_ui::link::open(url, cx);
                }
            }),
            Rc::new(|_, _, _| {}),
        );
        div()
            .relative()
            .border_t_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .id("update-notes")
                    .max_h(zoomed(NOTES_MAX_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(zoomed(INSET))
                    .py_4()
                    .gap_3()
                    .text_color(theme.foreground)
                    .font_family(theme.font_family.clone())
                    .text_size(zoomed(BODY_SIZE))
                    .line_height(zoomed(BODY_SIZE * 1.6))
                    .children(
                        self.document
                            .blocks
                            .iter()
                            .enumerate()
                            .map(|(index, block)| {
                                render_block(block, &ctx, &format!("n{index}"), cx)
                            }),
                    ),
            )
            .child(popup_scrollbar("update-notes-bar", &self.scroll))
    }

    fn footer(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let link = self.link.clone();
        h_flex()
            .px(zoomed(INSET))
            .py_3p5()
            .gap_2()
            .justify_end()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.foreground.opacity(0.035))
            .rounded_b(theme.radius_lg)
            .when_some(link, |row, link| {
                row.child(
                    Button::new("update-notes-web", "Open in Browser")
                        .size(FieldSize::Large)
                        .on_click(move |_, _, cx| vireo_ui::link::open(&link, cx)),
                )
            })
            .child(
                Button::new("update-notes-close", "Close")
                    .kind(ButtonKind::Primary)
                    .size(FieldSize::Large)
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
    }
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .child(self.header(cx))
            .child(self.notes(cx))
            .child(self.footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::is_web_address;

    #[test]
    fn only_web_pages_are_opened() {
        assert!(is_web_address("https://example.org/releases/1.0"));
        assert!(is_web_address("HTTP://example.org"));
        for url in [
            "file:///C:/tools/setup.exe",
            "//host/share/setup.exe",
            "ms-msdt:/id",
            "mailto:me@example.org",
            "",
            "https",
        ] {
            assert!(!is_web_address(url), "{url}");
        }
    }
}
