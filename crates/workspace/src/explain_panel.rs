//! The panel beside the editor that explains a diagnostic: what the tool that reported it says
//! about its code, drawn as the Markdown preview draws documents.
//!
//! The explanation is looked up off the interface thread, by [`vireo_explain`], so the panel
//! shows the diagnostic and what can be done with it at once and the text when it arrives. It
//! closes on Escape.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use vireo_explain::{Cache, Env, Explanation, Origin, Process, Subject};
use vireo_markdown::Document;
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, AppContext as _, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, KeyBinding, MouseButton, ParentElement as _,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
    relative,
};
use vireo_ui::loading::{Loading, Skeleton};
use vireo_ui::scrolled;
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::actions::{CloseExplain, ExplainError, KEY_CONTEXT as WORKSPACE_CONTEXT};
use crate::breadcrumbs;
use crate::keybindings::with_shortcut;
use crate::markdown_preview::{CopySelection, Ctx, code_spans, render_block};
use crate::problems_panel::Level;
use vireo_ui::zoom::{crisp, zoomed};

/// The key context of the panel, in which Escape closes it.
pub(crate) const KEY_CONTEXT: &str = "ExplainPanel";
/// How wide the panel is when the window has room for it.
pub(crate) const WIDTH: f32 = 440.0;
/// How long the copy button says that it copied.
const COPIED_FOR: Duration = Duration::from_millis(1600);
/// Space left of the header's icon, in line with the breadcrumbs' margin.
const HEADER_INSET: f32 = 12.0;
const BODY_SIZE: f32 = 13.5;

/// Registers the panel's shortcuts. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    let chord = if cfg!(target_os = "macos") {
        "cmd-k cmd-e"
    } else {
        "ctrl-k ctrl-e"
    };
    cx.bind_keys([
        KeyBinding::new(chord, ExplainError, Some(WORKSPACE_CONTEXT)),
        KeyBinding::new(copy, CopySelection, Some(KEY_CONTEXT)),
        KeyBinding::new("escape", CloseExplain, Some(KEY_CONTEXT)),
    ]);
}

/// A diagnostic to explain and where it was reported.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub subject: Subject,
    pub level: Level,
    /// The file it was reported in, with the one-based line and column.
    pub place: Option<Place>,
}

/// A position in a file.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
}

impl Place {
    /// `main.rs:12:5`: the file's name and the position.
    fn label(&self) -> String {
        let name = self
            .path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        format!("{name}:{}:{}", self.line, self.column)
    }
}

/// What the panel asks of the workspace.
pub(crate) enum ExplainEvent {
    /// Close the panel.
    Close,
    /// Show the place the diagnostic was reported at.
    Open(Place),
}

enum State {
    /// The tools are being asked.
    Reading,
    Ready {
        explanation: Explanation,
        document: Arc<Document>,
    },
}

pub(crate) struct ExplainPanel {
    target: Target,
    state: State,
    scroll: ScrollHandle,
    focus_handle: FocusHandle,
    /// Whether the text was copied just now, for the button's label.
    copied: bool,
    /// The lookup, and the pause after a copy; dropping them ends them.
    lookup: Task<()>,
    reset_copied: Task<()>,
}

impl EventEmitter<ExplainEvent> for ExplainPanel {}

impl Focusable for ExplainPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ExplainPanel {
    /// A panel that explains `target`, looking its tools up in `dir`, the project's folder.
    pub(crate) fn new(target: Target, dir: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            target: target.clone(),
            state: State::Reading,
            scroll: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            copied: false,
            lookup: Task::ready(()),
            reset_copied: Task::ready(()),
        };
        this.explain(target, dir, cx);
        this
    }

    /// Explains another diagnostic in the same panel.
    pub(crate) fn explain(&mut self, target: Target, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let subject = target.subject.clone();
        self.target = target;
        self.state = State::Reading;
        self.copied = false;
        self.scroll
            .set_offset(vireo_ui::gpui::point(px(0.0), px(0.0)));
        self.lookup = cx.spawn(async move |this, cx| {
            let (explanation, document) = cx
                .background_spawn(async move {
                    let runner = Process::in_dir(dir);
                    let cache = Cache::in_dir(cache_dir());
                    let explanation = vireo_explain::explain(
                        &subject,
                        Env {
                            runner: &runner,
                            cache: &cache,
                        },
                    );
                    let document = vireo_markdown::parse(&explanation.markdown);
                    (explanation, document)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.state = State::Ready {
                    explanation,
                    document: Arc::new(document),
                };
                cx.notify();
            });
        });
        cx.notify();
    }

    /// The text copied: the diagnostic, then its explanation.
    fn copy_text(&self) -> String {
        let subject = &self.target.subject;
        let origin: Vec<&str> = [subject.source.as_deref(), subject.code.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        let mut parts = vec![subject.message.clone()];
        if !origin.is_empty() {
            parts.push(origin.join(" "));
        }
        let mut text = parts.join(
            "
",
        );
        if let State::Ready { explanation, .. } = &self.state {
            text.push_str(
                "

",
            );
            text.push_str(explanation.markdown.trim());
            if let Some(url) = &explanation.docs_url {
                text.push_str(
                    "

",
                );
                text.push_str(url);
            }
        }
        text
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.copy_text()));
        self.copied = true;
        self.reset_copied = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = false;
                cx.notify();
            });
        });
        cx.notify();
    }
}

/// What stands in for the explanation while the tools read it: a note, and the lines of text
/// that are coming.
fn reading() -> impl IntoElement {
    const LINES: [f32; 5] = [0.92, 0.78, 0.86, 0.6, 0.35];
    v_flex()
        .gap_3()
        .child(Loading::new("Reading the explanation").text_size(zoomed(13.0)))
        .child(
            v_flex().gap_2().children(
                LINES
                    .iter()
                    .map(|share| Skeleton::new().w(relative(*share))),
            ),
        )
}

/// Where what the tools printed is kept between runs.
fn cache_dir() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join("cache").join("explain"))
}

/// Whether `url` is a web page. The links of an explanation come from language servers and
/// extensions, and only a page is opened from them: any other address would be handed to the
/// system, which starts whatever it is registered for.
fn is_web(url: &str) -> bool {
    let scheme = |scheme: &str| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    };
    scheme("https://") || scheme("http://")
}

impl Render for ExplainPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let editor_background = color(cx.vireo_theme().colors.editor_background);
        let ctx = Ctx::new(
            cx,
            None,
            Rc::new(move |url, _, cx| {
                if is_web(url) {
                    vireo_ui::link::open(url, cx);
                }
            }),
            Rc::new(|_, _, _| {}),
        );
        let body =
            match &self.state {
                State::Reading => reading().into_any_element(),
                State::Ready {
                    explanation,
                    document,
                } => {
                    v_flex()
                        .gap_3()
                        .child(origin_note(&explanation.origin, &ctx))
                        .child(div().h(zoomed(1.0)).bg(theme.border))
                        .children(document.blocks.iter().enumerate().map(|(index, block)| {
                            render_block(block, &ctx, &format!("x{index}"), cx)
                        }))
                        .into_any_element()
                }
            };
        v_flex()
            .id("explain-panel")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &CloseExplain, _, cx| cx.emit(ExplainEvent::Close)))
            .on_action(cx.listener(|_, _: &CopySelection, window, cx| {
                crate::markdown_preview::copy_selection(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.focus_handle, cx)),
            )
            .size_full()
            .bg(editor_background)
            .child(self.render_header(&ctx, cx))
            .child(
                scrolled(
                    div()
                        .id("explain-body")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .px_4()
                        .py_4()
                        .child(
                            v_flex()
                                .gap_4()
                                .text_color(theme.foreground)
                                .font_family(theme.font_family.clone())
                                .text_size(zoomed(BODY_SIZE))
                                .line_height(zoomed(BODY_SIZE * 1.6))
                                .child(self.render_card(&ctx, cx))
                                .child(self.render_actions(cx))
                                .child(body),
                        ),
                    &self.scroll,
                )
                .flex_1(),
            )
    }
}

impl ExplainPanel {
    /// The bar above the panel: what it is, what it explains, and the way to close it.
    fn render_header(&self, ctx: &Ctx, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &ctx.theme;
        h_flex()
            .flex_none()
            .h(crisp(breadcrumbs::HEIGHT))
            .pl(zoomed(HEADER_INSET))
            .pr_1()
            .gap_1p5()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .text_size(zoomed(12.0))
            .child(
                Icon::new(Lucide::Lightbulb)
                    .with_size(zoomed(13.0))
                    .text_color(ctx.link),
            )
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child("Explain"),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.muted_foreground)
                    .child(self.target.subject.title().to_owned()),
            )
            .child(
                IconButton::new("close-explain", Lucide::X)
                    .row()
                    .tooltip(with_shortcut("Close", &CloseExplain, cx))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(CloseExplain), cx)),
            )
    }

    /// The diagnostic as it was reported: its message, its tool and code, and where it is.
    fn render_card(&self, ctx: &Ctx, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = &ctx.theme;
        let (icon, tone): (Lucide, Hsla) = match self.target.level {
            Level::Error => (Lucide::CircleX, theme.danger),
            Level::Warning => (Lucide::TriangleAlert, theme.warning),
            Level::Info => (Lucide::Info, theme.info),
        };
        let subject = &self.target.subject;
        let origin = [subject.source.as_deref(), subject.code.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        let place = self.target.place.clone().map(|place| {
            let link = ctx.link;
            let label = place.label();
            div()
                .id("explain-place")
                .flex_none()
                .px_1()
                .rounded(zoomed(4.0))
                .cursor_pointer()
                .text_color(link)
                .hover(move |style| style.bg(link.opacity(0.14)))
                .child(label)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(ExplainEvent::Open(place.clone()));
                }))
        });
        // A flat quote: the severity's color in a slim bar beside the message, no box around it.
        h_flex()
            .items_stretch()
            .gap_3()
            .child(div().flex_none().w(zoomed(2.0)).rounded_full().bg(tone))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .py_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_start()
                            .child(
                                div().flex_none().mt(zoomed(3.0)).child(
                                    Icon::new(icon).with_size(zoomed(14.0)).text_color(tone),
                                ),
                            )
                            .child(div().flex_1().min_w_0().child(code_spans::text(
                                &subject.message,
                                ctx,
                                "xmessage",
                                theme.foreground,
                            ))),
                    )
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_x_3()
                            .gap_y_1()
                            .pl(zoomed(22.0))
                            .text_size(zoomed(12.0))
                            .text_color(theme.muted_foreground)
                            .child(
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(origin),
                            )
                            .children(place),
                    ),
            )
    }

    /// The buttons: the documentation, a copy of the explanation and a search.
    fn render_actions(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (docs, search) = match &self.state {
            State::Ready { explanation, .. } => (
                explanation.docs_url.clone().filter(|url| is_web(url)),
                Some(explanation.search_url.clone()),
            ),
            State::Reading => (None, None),
        };
        let documented = docs.is_some();
        let copied = self.copied;
        h_flex()
            .flex_wrap()
            .gap_2()
            .when_some(docs, |row, url| {
                row.child(
                    Button::new("explain-docs", "Open documentation")
                        .icon(Lucide::ExternalLink)
                        .kind(ButtonKind::Primary)
                        .size(FieldSize::Small)
                        .on_click(move |_, _, cx| vireo_ui::link::open(&url, cx)),
                )
            })
            .child(
                Button::new("explain-copy", if copied { "Copied" } else { "Copy" })
                    .icon(if copied { Lucide::Check } else { Lucide::Copy })
                    .size(FieldSize::Small)
                    .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
            )
            .when_some(search, |row, url| {
                row.child(
                    Button::new("explain-search", "Search the web")
                        .icon(Lucide::Search)
                        .kind(if documented {
                            ButtonKind::Ghost
                        } else {
                            ButtonKind::Primary
                        })
                        .size(FieldSize::Small)
                        .on_click(move |_, _, cx| vireo_ui::link::open(&url, cx)),
                )
            })
    }
}

/// A line that says where the text came from.
fn origin_note(origin: &Origin, ctx: &Ctx) -> impl IntoElement + use<> {
    let (icon, lead, command) = match origin {
        Origin::Tool(command) => (Lucide::SquareTerminal, "From", Some(command.clone())),
        Origin::Page => (
            Lucide::BookOpenText,
            "Only a documentation page is known",
            None,
        ),
        Origin::Nothing => (Lucide::SearchX, "No explanation is available here", None),
    };
    h_flex()
        .flex_wrap()
        .gap_x_1p5()
        .items_center()
        .text_size(zoomed(11.5))
        .text_color(ctx.theme.muted_foreground)
        .child(Icon::new(icon).with_size(zoomed(12.0)))
        .child(lead)
        .children(command.map(|command| {
            div()
                .font_family(ctx.theme.mono_font_family.clone())
                .text_color(ctx.theme.foreground.opacity(0.85))
                .child(command)
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_reads_as_file_line_and_column() {
        let place = Place {
            path: PathBuf::from("src").join("main.rs"),
            line: 12,
            column: 5,
        };
        assert_eq!(place.label(), "main.rs:12:5");
    }

    #[test]
    fn only_web_pages_are_opened_from_an_explanation() {
        assert!(is_web("https://doc.rust-lang.org/error_codes/E0308.html"));
        assert!(is_web("HTTP://example.com"));
        assert!(!is_web("file:///etc/passwd"));
        assert!(!is_web("\\\\host\\share\\tool.exe"));
        assert!(!is_web("vscode://open?url=x"));
        assert!(!is_web("javascript:alert(1)"));
        assert!(!is_web(""));
    }
}
