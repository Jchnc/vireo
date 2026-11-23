//! Live preview of a Markdown editor, drawn beside it.
//!
//! The preview reparses shortly after typing stops, off the UI thread, and
//! follows the cursor: the block holding it is scrolled into view.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use vireo_editor_view::{EditorEvent, EditorView, code_highlights};
use vireo_markdown::{Align, Block, Document, Inline, ListItem, Style};
use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontStyle, FontWeight, Hsla,
    InteractiveElement as _, InteractiveText, IntoElement, ParentElement as _, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _,
    StyledText, Subscription, Task, TextRun, UnderlineStyle, Window, div, font, img, px,
};
use vireo_ui::{ActiveVireoTheme as _, color};

const REPARSE_DELAY: Duration = Duration::from_millis(80);
const MAX_WIDTH: f32 = 780.0;
const BODY_SIZE: f32 = 14.0;

pub(crate) struct MarkdownPreview {
    source: Entity<EditorView>,
    document: Arc<Document>,
    scroll: ScrollHandle,
    /// Top-level block shown last for the cursor, to scroll only on change.
    followed: Option<usize>,
    parse: Task<()>,
    events: Subscription,
}

impl MarkdownPreview {
    pub(crate) fn new(
        source: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let events = Self::watch(&source, window, cx);
        let mut this = Self {
            source,
            document: Arc::new(Document::default()),
            scroll: ScrollHandle::new(),
            followed: None,
            parse: Task::ready(()),
            events,
        };
        this.reparse(Duration::ZERO, cx);
        this
    }

    fn watch(
        source: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(source, window, |this, _, event, _, cx| match event {
            EditorEvent::Changed => this.reparse(REPARSE_DELAY, cx),
            EditorEvent::SelectionsChanged => this.follow_cursor(cx),
            _ => {}
        })
    }

    pub(crate) fn source(&self) -> &Entity<EditorView> {
        &self.source
    }

    /// Shows another editor's text.
    pub(crate) fn set_source(
        &mut self,
        source: Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source == self.source {
            return;
        }
        self.events = Self::watch(&source, window, cx);
        self.source = source;
        self.followed = None;
        self.reparse(Duration::ZERO, cx);
    }

    fn reparse(&mut self, delay: Duration, cx: &mut Context<Self>) {
        // Ropes share their nodes, so taking the text for parsing is cheap
        // until it is flattened on the background thread.
        let rope = self.source.read(cx).editor().buffer().rope().clone();
        self.parse = cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let document = cx
                .background_spawn(async move { vireo_markdown::parse(&rope.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.document = Arc::new(document);
                this.followed = None;
                this.follow_cursor(cx);
                cx.notify();
            });
        });
    }

    fn follow_cursor(&mut self, cx: &mut Context<Self>) {
        let row = self.source.read(cx).editor().cursor_point().row;
        let block = self.document.block_index_at_line(row);
        if block != self.followed {
            self.followed = block;
            if let Some(block) = block {
                self.scroll.scroll_to_item(block);
            }
            cx.notify();
        }
    }

    /// Directory that relative image paths are resolved against.
    fn base_dir(&self, cx: &App) -> Option<PathBuf> {
        let path = self.source.read(cx).path()?;
        // Images of remote files would need a network load; they are shown
        // by their description instead.
        if vireo_remote::is_remote_path(path) {
            return None;
        }
        path.parent().map(PathBuf::from)
    }
}

/// Everything rendering needs, gathered once per frame.
struct Ctx {
    theme: Theme,
    ui_font: SharedString,
    mono_font: SharedString,
    code_background: Hsla,
    link: Hsla,
    base_dir: Option<PathBuf>,
    alert_colors: [(&'static str, Hsla); 5],
}

impl Render for MarkdownPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let colors = cx.vireo_theme().colors.clone();
        let to_hsla = |value| Hsla::from(color(value));
        let ctx = Ctx {
            ui_font: theme.font_family.clone(),
            mono_font: theme.mono_font_family.clone(),
            code_background: to_hsla(colors.surface),
            link: to_hsla(colors.accent),
            base_dir: self.base_dir(cx),
            alert_colors: [
                ("note", to_hsla(colors.info)),
                ("tip", to_hsla(colors.success)),
                ("important", to_hsla(colors.accent)),
                ("warning", to_hsla(colors.warning)),
                ("caution", to_hsla(colors.error)),
            ],
            theme,
        };
        let document = Arc::clone(&self.document);
        let blocks = document.blocks.iter().enumerate().map(|(index, block)| {
            div()
                .w_full()
                .child(render_block(block, &ctx, &format!("b{index}"), cx))
        });

        div()
            .id("markdown-preview")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .bg(color(colors.editor_background))
            .text_color(ctx.theme.foreground)
            .font_family(ctx.ui_font.clone())
            .text_size(px(BODY_SIZE))
            .line_height(px(BODY_SIZE * 1.6))
            .child(
                v_flex()
                    .max_w(px(MAX_WIDTH))
                    .mx_auto()
                    .px_8()
                    .py_6()
                    .gap_3()
                    .children(blocks),
            )
    }
}

fn render_block(
    block: &Block,
    ctx: &Ctx,
    id: &str,
    cx: &mut Context<MarkdownPreview>,
) -> AnyElement {
    let theme = &ctx.theme;
    match block {
        Block::Heading { level, content, .. } => {
            let (size, border) = match level {
                1 => (26.0, true),
                2 => (21.0, true),
                3 => (17.5, false),
                4 => (15.5, false),
                _ => (14.0, false),
            };
            div()
                .mt_2()
                .pb(px(if border { 6.0 } else { 0.0 }))
                .when(border, |el| el.border_b_1().border_color(theme.border))
                .text_size(px(size))
                .line_height(px(size * 1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .when(*level >= 6, |el| el.text_color(theme.muted_foreground))
                .child(render_inline(content, ctx, id, Some(FontWeight::SEMIBOLD)))
                .into_any_element()
        }
        Block::Paragraph { content, .. } => div()
            .child(render_inline(content, ctx, id, None))
            .into_any_element(),
        Block::Code { language, code, .. } => render_code(language.as_deref(), code, ctx, id, cx),
        Block::Quote { alert, blocks, .. } => render_quote(alert.as_deref(), blocks, ctx, id, cx),
        Block::List { start, items, .. } => v_flex()
            .gap_1()
            .children(items.iter().enumerate().map(|(index, item)| {
                let marker = start.map(|start| format!("{}.", start + index as u64));
                render_item(item, marker, ctx, &format!("{id}-{index}"), cx)
            }))
            .into_any_element(),
        Block::Table {
            alignments,
            header,
            rows,
            ..
        } => render_table(alignments, header, rows, ctx, id),
        Block::Rule { .. } => div().my_2().h(px(1.0)).bg(theme.border).into_any_element(),
        Block::Html { html, .. } => div()
            .p_2()
            .rounded(px(4.0))
            .bg(ctx.code_background)
            .font(font(ctx.mono_font.clone()))
            .text_size(px(12.5))
            .text_color(theme.muted_foreground)
            .child(html.clone())
            .into_any_element(),
        Block::Image { url, alt, .. } => {
            let local = ctx
                .base_dir
                .as_ref()
                .filter(|_| !url.contains("://"))
                .map(|dir| dir.join(url));
            match local {
                Some(path) => img(path).max_w_full().rounded(px(4.0)).into_any_element(),
                None => div()
                    .text_color(theme.muted_foreground)
                    .child(format!("[{alt}]"))
                    .into_any_element(),
            }
        }
    }
}

fn render_code(language: Option<&str>, code: &str, ctx: &Ctx, id: &str, cx: &App) -> AnyElement {
    let highlights = language
        .map(|language| code_highlights(language, code, cx))
        .unwrap_or_default();
    div()
        .id(SharedString::from(format!("{id}-code")))
        .w_full()
        .overflow_x_scroll()
        .p_3()
        .rounded(px(6.0))
        .bg(ctx.code_background)
        .border_1()
        .border_color(ctx.theme.border)
        .font(font(ctx.mono_font.clone()))
        .text_size(px(12.5))
        .line_height(px(19.0))
        .child(div().whitespace_nowrap().child(
            StyledText::new(SharedString::from(code.to_owned())).with_highlights(highlights),
        ))
        .into_any_element()
}

fn render_quote(
    alert: Option<&str>,
    blocks: &[Block],
    ctx: &Ctx,
    id: &str,
    cx: &mut Context<MarkdownPreview>,
) -> AnyElement {
    let theme = &ctx.theme;
    let tone = alert.and_then(|kind| {
        ctx.alert_colors
            .iter()
            .find(|(name, _)| *name == kind)
            .map(|(_, color)| *color)
    });
    let children = blocks
        .iter()
        .enumerate()
        .map(|(index, block)| render_block(block, ctx, &format!("{id}-{index}"), cx))
        .collect::<Vec<_>>();
    v_flex()
        .gap_2()
        .pl_3()
        .py_1()
        .border_l(px(3.0))
        .border_color(tone.unwrap_or(theme.border))
        .when(tone.is_none(), |el| el.text_color(theme.muted_foreground))
        .when_some(alert.zip(tone), |el, (kind, tone)| {
            let mut title = kind.to_owned();
            if let Some(first) = title.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            el.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tone)
                    .child(title),
            )
        })
        .children(children)
        .into_any_element()
}

fn render_item(
    item: &ListItem,
    marker: Option<String>,
    ctx: &Ctx,
    id: &str,
    cx: &mut Context<MarkdownPreview>,
) -> AnyElement {
    let theme = &ctx.theme;
    let gutter: AnyElement = match (item.task, marker) {
        (Some(checked), _) => div()
            .mt(px(4.0))
            .size(px(14.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .border_1()
            .border_color(if checked { theme.primary } else { theme.border })
            .when(checked, |el| {
                el.bg(theme.primary).child(
                    Icon::new(IconName::Check)
                        .with_size(px(11.0))
                        .text_color(theme.primary_foreground),
                )
            })
            .into_any_element(),
        (None, Some(number)) => div()
            .text_color(theme.muted_foreground)
            .child(number)
            .into_any_element(),
        (None, None) => div()
            .text_color(theme.muted_foreground)
            .child("\u{2022}")
            .into_any_element(),
    };
    let blocks = item
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| render_block(block, ctx, &format!("{id}-{index}"), cx))
        .collect::<Vec<_>>();
    h_flex()
        .items_start()
        .gap_2()
        .child(
            div()
                .flex_none()
                .w(px(22.0))
                .flex()
                .justify_end()
                .child(gutter),
        )
        .child(v_flex().flex_1().min_w_0().gap_1().children(blocks))
        .into_any_element()
}

fn render_table(
    alignments: &[Align],
    header: &[Inline],
    rows: &[Vec<Inline>],
    ctx: &Ctx,
    id: &str,
) -> AnyElement {
    let theme = ctx.theme.clone();
    let columns = header.len().max(1);
    let cell = |content: &Inline, column: usize, cell_id: String, bold: bool| {
        let align = alignments.get(column).copied().unwrap_or(Align::None);
        div()
            .flex_1()
            .min_w(px(60.0))
            .px_3()
            .py_1p5()
            .border_r_1()
            .border_color(theme.border)
            .flex()
            .map(|el| match align {
                Align::Center => el.justify_center(),
                Align::Right => el.justify_end(),
                Align::None | Align::Left => el,
            })
            .child(render_inline(
                content,
                ctx,
                &cell_id,
                bold.then_some(FontWeight::SEMIBOLD),
            ))
    };
    let header_row = h_flex()
        .bg(ctx.code_background)
        .border_b_1()
        .border_color(theme.border)
        .children(
            header
                .iter()
                .enumerate()
                .map(|(column, content)| cell(content, column, format!("{id}-h{column}"), true))
                .collect::<Vec<_>>(),
        );
    let body = rows
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            h_flex()
                .when(row + 1 < rows.len(), |el| {
                    el.border_b_1().border_color(theme.border)
                })
                .children(
                    (0..columns)
                        .map(|column| {
                            let empty = Inline::default();
                            let content = cells.get(column).unwrap_or(&empty);
                            cell(content, column, format!("{id}-{row}-{column}"), false)
                        })
                        .collect::<Vec<_>>(),
                )
        })
        .collect::<Vec<_>>();
    v_flex()
        .border_1()
        .border_color(theme.border)
        .rounded(px(4.0))
        .overflow_hidden()
        .child(header_row)
        .children(body)
        .into_any_element()
}

/// Inline text with its styles as text runs; links open in the browser.
fn render_inline(content: &Inline, ctx: &Ctx, id: &str, weight: Option<FontWeight>) -> AnyElement {
    let theme = &ctx.theme;
    let base = weight.unwrap_or(FontWeight::NORMAL);
    let run = |len: usize, style: Option<&Style>| {
        let style = style.cloned().unwrap_or_default();
        let mut run_font = font(if style.code {
            ctx.mono_font.clone()
        } else {
            ctx.ui_font.clone()
        });
        run_font.weight = if style.bold { FontWeight::BOLD } else { base };
        if style.italic {
            run_font.style = FontStyle::Italic;
        }
        let link = style.link.is_some();
        let text_color = if link { ctx.link } else { theme.foreground };
        TextRun {
            len,
            font: run_font,
            color: text_color,
            background_color: style.code.then_some(ctx.code_background),
            underline: link.then_some(UnderlineStyle {
                color: Some(text_color.opacity(0.5)),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: style.strikethrough.then_some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(theme.foreground),
            }),
        }
    };

    let mut runs = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut at = 0;
    for span in &content.spans {
        if span.range.start > at {
            runs.push(run(span.range.start - at, None));
        }
        runs.push(run(span.range.len(), Some(&span.style)));
        if let Some(url) = &span.style.link {
            links.push((span.range.clone(), url.clone()));
        }
        at = span.range.end;
    }
    if at < content.text.len() {
        runs.push(run(content.text.len() - at, None));
    }
    let text = StyledText::new(SharedString::from(content.text.clone())).with_runs(runs);
    if links.is_empty() {
        return text.into_any_element();
    }
    let ranges = links.iter().map(|(range, _)| range.clone()).collect();
    InteractiveText::new(SharedString::from(id.to_owned()), text)
        .on_click(ranges, move |index, _, cx| {
            if let Some((_, url)) = links.get(index)
                && (url.starts_with("http://")
                    || url.starts_with("https://")
                    || url.starts_with("mailto:"))
            {
                cx.open_url(url);
            }
        })
        .into_any_element()
}
