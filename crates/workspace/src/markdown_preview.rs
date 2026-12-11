//! Live preview of a Markdown editor, drawn beside it.
//!
//! The preview reparses shortly after typing stops, off the UI thread, and
//! scrolls with the editor both ways. Its text can be selected and copied,
//! and its links open on a click: web pages in the browser, files in a tab,
//! and headings of the same document in place. A link under the pointer is
//! tinted and its target shown in a chip, as browsers show it. A header names
//! the file and closes the preview.

pub(crate) mod code_spans;
mod layout;
pub(crate) mod toggle;

use std::cell::Cell;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use vireo_editor_view::{EditorEvent, EditorView, code_highlights};
use vireo_markdown::{Align, Block, Document, Inline, ListItem, Style};
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::base::TextSelection;
use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    MouseButton, ParentElement as _, Pixels, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledImage as _,
    Subscription, Task, TextRun, UnderlineStyle, Window, actions, div, font, img, point, px,
    relative,
};
use vireo_ui::scrolled;
use vireo_ui::surface::{Surface, popover};
use vireo_ui::{ActiveVireoTheme as _, LinkHover, OnLink, OnLinkHover, SelectableText, color};

use crate::actions::TogglePreview;
use crate::breadcrumbs;
use crate::keybindings::with_shortcut;
use crate::workspace::file_name;
use layout::{BlockLayout, WINDOWED_FROM};

// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::zoom::{crisp, zoomed};

const REPARSE_DELAY: Duration = Duration::from_millis(80);
const MAX_WIDTH: f32 = 780.0;
const BODY_SIZE: f32 = 14.0;
/// Space above the first block; a synced block lands this far from the top.
const TOP_PADDING: f32 = 24.0;
/// The height of the view to draw for before it has been laid out.
const FIRST_VIEW: f32 = 900.0;
const KEY_CONTEXT: &str = "MarkdownPreview";
/// Space left of the header's icon, in line with the breadcrumbs' margin.
const HEADER_INSET: f32 = 12.0;

actions!(markdown_preview, [CopySelection]);

/// Registers the preview shortcuts. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let copy = if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    };
    cx.bind_keys([
        KeyBinding::new(copy, CopySelection, Some(KEY_CONTEXT)),
        // The preview is closed the way it is opened: from its own focus too.
        KeyBinding::new("escape", TogglePreview, Some(KEY_CONTEXT)),
    ]);
}

/// What the preview asks of the workspace.
pub(crate) enum PreviewEvent {
    /// A link to a local file was clicked.
    OpenFile(PathBuf),
}

pub(crate) struct MarkdownPreview {
    source: Entity<EditorView>,
    document: Arc<Document>,
    scroll: ScrollHandle,
    /// Where the blocks are, for a document long enough to draw only some of them.
    layout: BlockLayout,
    /// Whether the document is drawn that way, which tells where block positions come from.
    windowed: bool,
    focus_handle: FocusHandle,
    /// Scroll the preview to the editor once the new document is laid out.
    sync_pending: bool,
    /// Target of the link under the pointer, shown in a chip.
    hovered_link: Option<SharedString>,
    parse: Task<()>,
    events: Subscription,
}

impl EventEmitter<PreviewEvent> for MarkdownPreview {}

impl Focusable for MarkdownPreview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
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
            layout: BlockLayout::default(),
            windowed: false,
            focus_handle: cx.focus_handle(),
            sync_pending: true,
            hovered_link: None,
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
            EditorEvent::Scrolled => this.sync_from_editor(cx),
            _ => {}
        })
    }

    /// Lines the preview up with the editor again once it is laid out, as
    /// after a resize rewraps it.
    pub(crate) fn resync(&mut self, cx: &mut Context<Self>) {
        self.sync_pending = true;
        cx.notify();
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
        self.sync_pending = true;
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
                this.layout.restart(document.blocks.len());
                this.document = Arc::new(document);
                // The link may be gone, and with it the pointer's hover.
                this.hovered_link = None;
                cx.notify();
            });
        });
    }

    // ---- scroll sync ----
    //
    // Blocks are the scrolled element's children, so the scroll handle knows
    // where each one is laid out; source lines between two block starts map
    // linearly onto the space between the two blocks.

    /// Top of block `index` in content coordinates, from the last layout.
    fn block_top(&self, index: usize) -> Option<f32> {
        if self.windowed {
            // Blocks that are not drawn have no layout of their own.
            return self.layout.top_of(index);
        }
        let bounds = self.scroll.bounds_for_item(index)?;
        Some((bounds.top() - self.scroll.bounds().top()).as_f32())
    }

    /// Source line where the block after `index` starts, or the line count.
    fn next_line(&self, index: usize, cx: &App) -> f32 {
        self.document.blocks.get(index + 1).map_or_else(
            || line_f32(self.source.read(cx).editor().buffer().line_count()),
            |block| line_f32(block.line()),
        )
    }

    /// Scrolls the preview to show what the top of the editor shows.
    fn sync_from_editor(&mut self, cx: &mut Context<Self>) {
        let line = self.source.read(cx).top_line();
        let Some(index) = self.document.block_index_at_line(line_index(line)) else {
            self.set_offset(0.0, cx);
            return;
        };
        let Some(top) = self.block_top(index) else {
            return;
        };
        let start = line_f32(self.document.blocks[index].line());
        let end = self.next_line(index, cx);
        let bottom = self.block_top(index + 1).unwrap_or_else(|| {
            top + self
                .scroll
                .bounds_for_item(index)
                .map_or(0.0, |bounds| bounds.size.height.as_f32())
        });
        let fraction = if end > start {
            ((line - start) / (end - start)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.set_offset(top + fraction * (bottom - top) - TOP_PADDING, cx);
    }

    fn set_offset(&mut self, target: f32, cx: &mut Context<Self>) {
        let max = self.scroll.max_offset().y.as_f32();
        let target = target.clamp(0.0, max.max(0.0));
        if (self.scroll.offset().y.as_f32() + target).abs() > 0.5 {
            self.scroll.set_offset(point(px(0.0), px(-target)));
            cx.notify();
        }
    }

    /// Scrolls the editor to the source of what the top of the preview shows.
    fn sync_to_editor(&mut self, cx: &mut Context<Self>) {
        let view_top = -self.scroll.offset().y.as_f32() + TOP_PADDING;
        let count = self.document.blocks.len();
        let index = if self.windowed {
            self.layout.index_at(view_top)
        } else {
            (0..count)
                .take_while(|index| self.block_top(*index).is_some_and(|top| top <= view_top))
                .last()
        };
        let line = match index {
            None => 0.0,
            Some(index) => {
                let top = self.block_top(index).unwrap_or(0.0);
                let bottom = self
                    .block_top(index + 1)
                    .unwrap_or(top + 1.0)
                    .max(top + 1.0);
                let fraction = ((view_top - top) / (bottom - top)).clamp(0.0, 1.0);
                let start = line_f32(self.document.blocks[index].line());
                start + fraction * (self.next_line(index, cx) - start)
            }
        };
        self.source
            .update(cx, |view, cx| view.scroll_to_line(line, cx));
    }

    // ---- links and copying ----

    fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        self.hovered_link = None;
        if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
            vireo_ui::link::open(url, cx);
            return;
        }
        if let Some(anchor) = url.strip_prefix('#') {
            self.go_to_heading(anchor, cx);
            return;
        }
        let Some(base) = self.base_dir(cx) else {
            return;
        };
        let path = url.split('#').next().unwrap_or(url);
        if let Some(path) = local_path(&base, path).filter(|path| path.is_file()) {
            cx.emit(PreviewEvent::OpenFile(path));
        }
    }

    /// Scrolls to the heading whose GitHub-style anchor is `anchor`.
    fn go_to_heading(&mut self, anchor: &str, cx: &mut Context<Self>) {
        let anchor = percent_decode(anchor).to_lowercase();
        let index = self.document.blocks.iter().position(|block| {
            matches!(block, Block::Heading { content, .. } if slug(&content.text) == anchor)
        });
        if let Some(top) = index.and_then(|index| self.block_top(index)) {
            self.set_offset(top - TOP_PADDING, cx);
            self.sync_to_editor(cx);
        }
    }

    /// Follows the pointer onto and off links.
    fn set_hover(&mut self, hover: LinkHover<'_>, cx: &mut Context<Self>) {
        let before = self.hovered_link.clone();
        match hover {
            LinkHover::Over(url) => self.hovered_link = Some(SharedString::from(url.to_owned())),
            LinkHover::Off(url) => {
                if self.hovered_link.as_deref() == Some(url) {
                    self.hovered_link = None;
                }
            }
        }
        if self.hovered_link != before {
            cx.notify();
        }
    }

    /// Directory that relative image and link paths are resolved against.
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

/// Copies the text selected in the window; with none selected the key goes on to whatever else
/// listens for it.
pub(crate) fn copy_selection<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    let text = TextSelection::selected_text(window, cx);
    if text.trim().is_empty() {
        cx.propagate();
        return;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

#[expect(
    clippy::cast_precision_loss,
    reason = "line numbers stay far below 2^24"
)]
fn line_f32(line: usize) -> f32 {
    line as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a non-negative line number"
)]
fn line_index(line: f32) -> usize {
    line.max(0.0).floor() as usize
}

/// The anchor GitHub gives a heading: lowercase, spaces as dashes, and
/// punctuation other than dashes and underscores dropped.
fn slug(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// `%20` and other escapes in a link target turned back into characters.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let Some(byte) = text
                .get(at + 1..at + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// The file the image `url` names: a path relative to `base`, an absolute
/// one or a `file:` address, with its escapes undone and any query or
/// fragment dropped. Web addresses and other schemes name no file.
fn local_image(base: &Path, url: &str) -> Option<PathBuf> {
    let url = url.split(['#', '?']).next().unwrap_or(url);
    let target = match url.strip_prefix("file://") {
        // `file:///home/a.png` names a path from the root; on Windows,
        // `file:///C:/a.png` names `C:/a.png`.
        Some(rest) => rest
            .strip_prefix('/')
            .filter(|drive| cfg!(windows) && drive.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(rest),
        None if url.starts_with("//") || url.contains("://") || url.starts_with("data:") => {
            return None;
        }
        None => url,
    };
    if target.is_empty() {
        return None;
    }
    local_path(base, target)
}

/// The path that `target`, with its escapes, names in a document of the folder `base`, unless it
/// is on another computer. Decoding can make `%5C%5Chost%5Cshare` a share, and a path that names
/// one replaces `base` when it is joined: looking it up, or loading it, connects to that host and
/// offers it the user's credentials. Such a path is not followed, unless `base` is on that share.
fn local_path(base: &Path, target: &str) -> Option<PathBuf> {
    let path = base.join(percent_decode(target));
    let abroad = vireo_fs::is_network_path(&path) && !path.starts_with(base);
    (!abroad).then_some(path)
}

/// The file `relative` names in `dir`, if it is a file that stays inside it once links are
/// followed. `relative` is judged by its spelling first: one that is rooted, names a drive or a
/// share, or climbs out with `..` is refused before the disk is asked, because asking about a
/// share on another machine connects to it. An empty `dir` holds nothing.
pub(crate) fn contained_file(dir: &Path, relative: &str) -> Option<PathBuf> {
    let stays = Path::new(relative)
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !stays || dir.as_os_str().is_empty() {
        return None;
    }
    let root = std::fs::canonicalize(dir).ok()?;
    let path = std::fs::canonicalize(root.join(relative)).ok()?;
    (path.starts_with(&root) && path.is_file()).then_some(path)
}

/// The file the image `url` names in a document an extension wrote: a path of `dir` that stays
/// inside it, with its escapes undone. Unlike a document of the project, it names no file by an
/// absolute path or a `file:` address, since the extension does not hold the right to read there.
fn confined_image(dir: &Path, url: &str) -> Option<PathBuf> {
    let url = url.split(['#', '?']).next().unwrap_or(url);
    if url.starts_with("file:")
        || url.starts_with("//")
        || url.contains("://")
        || url.starts_with("data:")
    {
        return None;
    }
    contained_file(dir, &percent_decode(url))
}

/// Everything rendering needs, gathered once per frame.
pub(crate) struct Ctx {
    pub(crate) theme: Theme,
    ui_font: SharedString,
    mono_font: SharedString,
    code_background: Hsla,
    pub(crate) link: Hsla,
    selection: Hsla,
    base_dir: Option<PathBuf>,
    /// Whether the document is an extension's, whose images may only be files of `base_dir`.
    confined: bool,
    alert_colors: [(&'static str, Hsla); 5],
    /// Reading order of the next piece of text, for selection.
    order: Cell<u64>,
    on_link: OnLink,
    on_hover: OnLinkHover,
}

impl Ctx {
    /// The look of the current theme, with links resolved against `base_dir` and handed to
    /// `on_link` and `on_hover`.
    pub(crate) fn new(
        cx: &App,
        base_dir: Option<PathBuf>,
        on_link: OnLink,
        on_hover: OnLinkHover,
    ) -> Self {
        let theme = cx.theme().clone();
        let colors = &cx.vireo_theme().colors;
        let to_hsla = |value| Hsla::from(color(value));
        Self {
            ui_font: theme.font_family.clone(),
            mono_font: theme.mono_font_family.clone(),
            code_background: to_hsla(colors.surface),
            link: to_hsla(colors.accent),
            selection: to_hsla(colors.selection),
            base_dir,
            confined: false,
            alert_colors: [
                ("note", to_hsla(colors.info)),
                ("tip", to_hsla(colors.success)),
                ("important", to_hsla(colors.accent)),
                ("warning", to_hsla(colors.warning)),
                ("caution", to_hsla(colors.error)),
            ],
            theme,
            order: Cell::new(0),
            on_link,
            on_hover,
        }
    }

    /// The document is an extension's: its images are files of `base_dir` and no others.
    pub(crate) fn confined(mut self) -> Self {
        self.confined = true;
        self
    }

    fn next_order(&self) -> u64 {
        let order = self.order.get();
        self.order.set(order + 1);
        order
    }
}

/// The space between blocks: three quarters of a rem, as `gap_3` makes it, which the spaces that
/// stand for blocks that are not drawn have to count.
fn block_gap() -> Pixels {
    vireo_ui::zoom::rem_size() * 0.75
}

impl MarkdownPreview {
    /// The blocks to draw, each a direct child of the scrolled element, so
    /// that the scroll handle reports where it is; see the scroll sync above.
    ///
    /// A long document draws only the blocks in and near the view, between
    /// two spaces for the others, as [`BlockLayout`] works out.
    fn block_elements(&mut self, ctx: &Ctx, cx: &App) -> Vec<AnyElement> {
        let document = Arc::clone(&self.document);
        let draw = |index: usize, block: &Block| {
            div()
                .w_full()
                .max_w(zoomed(MAX_WIDTH))
                .mx_auto()
                .px_8()
                .child(render_block(block, ctx, &format!("b{index}"), cx))
                .into_any_element()
        };
        self.windowed = document.blocks.len() >= WINDOWED_FROM;
        if !self.windowed {
            return document
                .blocks
                .iter()
                .enumerate()
                .map(|(index, block)| draw(index, block))
                .collect();
        }
        let (gap, lead) = (block_gap().as_f32(), zoomed(TOP_PADDING).as_f32());
        let bounds = self.scroll.bounds();
        self.layout
            .measured_at(bounds.size.width.as_f32(), vireo_ui::zoom::factor());
        let heights: Vec<(usize, f32)> = self
            .layout
            .drawn()
            .filter_map(|(block, child)| {
                Some((
                    block,
                    self.scroll.bounds_for_item(child)?.size.height.as_f32(),
                ))
            })
            .collect();
        let scroll_top = -self.scroll.offset().y.as_f32();
        let moved = self.layout.update(heights, (scroll_top, lead, gap));
        // Blocks above the view that were not what they were taken for would
        // push what is in it away.
        let scroll_top = if moved.abs() > 0.5 {
            self.scroll
                .set_offset(point(px(0.0), px(-(scroll_top + moved))));
            scroll_top + moved
        } else {
            scroll_top
        };
        // Before the first layout the view is not known; it is about a screen.
        let view = match bounds.size.height.as_f32() {
            height if height > 1.0 => height,
            _ => FIRST_VIEW,
        };
        let window = self.layout.window(scroll_top, view, gap, lead);
        let space = |height: f32| div().flex_none().h(px(height)).into_any_element();
        window
            .before
            .map(space)
            .into_iter()
            .chain(
                window
                    .blocks
                    .map(|index| draw(index, &document.blocks[index])),
            )
            .chain(window.after.map(space))
            .collect()
    }
}

impl Render for MarkdownPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.sync_pending && !self.document.blocks.is_empty() {
            self.sync_pending = false;
            // The blocks of the new document are laid out by then.
            let this = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = this.update(cx, MarkdownPreview::sync_from_editor);
            });
        }
        let colors = cx.vireo_theme().colors.clone();
        let to_hsla = |value| Hsla::from(color(value));
        let this = cx.entity().downgrade();
        let hover_target = this.clone();
        let ctx = Ctx::new(
            cx,
            self.base_dir(cx),
            Rc::new(move |url, _, cx| {
                let _ = this.update(cx, |this, cx| this.open_link(url, cx));
            }),
            Rc::new(move |hover, _, cx| {
                let _ = hover_target.update(cx, |this, cx| this.set_hover(hover, cx));
            }),
        );
        let blocks = self.block_elements(&ctx, cx);

        let body = div()
            .id("markdown-preview-body")
            .on_scroll(cx.listener(|this, _, window, cx| {
                // The link under the pointer moves away with the content.
                this.hovered_link = None;
                // The scroll itself is applied by the element; follow it
                // once it has been.
                cx.defer_in(window, |this, _, cx| this.sync_to_editor(cx));
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap(block_gap())
            .pt(zoomed(TOP_PADDING))
            .pb_6()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .text_color(ctx.theme.foreground)
            .font_family(ctx.ui_font.clone())
            .text_size(zoomed(BODY_SIZE))
            .line_height(zoomed(BODY_SIZE * 1.6))
            .children(blocks)
            // Room to scroll the last blocks to the top, as the editor
            // scrolls past its last line; anchors near the end land there.
            .child(div().flex_none().h(zoomed(
                (self.scroll.bounds().size.height.as_f32() - TOP_PADDING * 3.0).max(0.0),
            )));

        v_flex()
            .id("markdown-preview")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &CopySelection, window, cx| {
                copy_selection(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .size_full()
            .bg(color(colors.editor_background))
            .child(self.render_header(&ctx.theme, to_hsla(colors.accent), cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(scrolled(body, &self.scroll))
                    .children(self.hovered_link.as_ref().map(|url| link_chip(url, &ctx))),
            )
    }
}

impl MarkdownPreview {
    /// The bar above the preview: what it shows, and the way to close it.
    fn render_header(
        &self,
        theme: &Theme,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = file_name(self.source.read(cx).path());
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
                Icon::new(Lucide::BookOpenText)
                    .with_size(zoomed(13.0))
                    .text_color(accent),
            )
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child("Preview"),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.muted_foreground)
                    .child(name),
            )
            .child(
                IconButton::new("close-preview", Lucide::X)
                    .row()
                    .tooltip(with_shortcut("Close Preview", &TogglePreview, cx))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(TogglePreview), cx)),
            )
    }
}

/// What a link opens, as the icon of its chip.
fn link_icon(url: &str) -> Lucide {
    if url.starts_with("mailto:") {
        Lucide::Mail
    } else if url.starts_with('#') {
        Lucide::Hash
    } else if url.contains("://") {
        Lucide::ExternalLink
    } else {
        Lucide::FileText
    }
}

/// The target of the link under the pointer, in the corner of the preview as
/// browsers show it. It takes no pointer events, so it never hides a link
/// from the pointer.
fn link_chip(url: &SharedString, ctx: &Ctx) -> impl IntoElement + use<> {
    let theme = &ctx.theme;
    popover(h_flex(), theme, Surface::Small)
        .absolute()
        .left(zoomed(12.0))
        .bottom(zoomed(12.0))
        .max_w(relative(0.9))
        .gap_1p5()
        .items_center()
        .px_2()
        .py_1()
        .text_size(zoomed(12.0))
        .child(
            Icon::new(link_icon(url))
                .with_size(zoomed(12.0))
                .text_color(ctx.link),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(url.clone()),
        )
}

/// One block of a document, drawn with `ctx`; `id` tells it from the others.
pub(crate) fn render_block(block: &Block, ctx: &Ctx, id: &str, cx: &App) -> AnyElement {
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
                .text_size(zoomed(size))
                .line_height(zoomed(size * 1.3))
                .font_weight(FontWeight::SEMIBOLD)
                .when(*level >= 6, |el| el.text_color(theme.muted_foreground))
                .child(render_inline(content, ctx, id, Some(FontWeight::SEMIBOLD)))
                .into_any_element()
        }
        Block::Paragraph { content, .. } => div()
            .child(render_inline(content, ctx, id, None))
            .into_any_element(),
        Block::Code { language, code, .. } => {
            render_code(language.as_deref(), code, None, ctx, id, cx)
        }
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
        Block::Rule { .. } => div()
            .my_2()
            .h(zoomed(1.0))
            .bg(theme.border)
            .into_any_element(),
        Block::Html { html, .. } => div()
            .p_2()
            .rounded(zoomed(4.0))
            .bg(ctx.code_background)
            .text_size(zoomed(12.5))
            .child(plain_text(
                html,
                ctx,
                &format!("{id}-html"),
                ctx.mono_font.clone(),
                theme.muted_foreground,
            ))
            .into_any_element(),
        Block::Image { url, alt, .. } => {
            let described = {
                let (alt, color) = (alt.clone(), theme.muted_foreground);
                move || {
                    div()
                        .text_color(color)
                        .child(format!("[{alt}]"))
                        .into_any_element()
                }
            };
            let image = ctx.base_dir.as_deref().and_then(|dir| {
                if ctx.confined {
                    confined_image(dir, url)
                } else {
                    local_image(dir, url)
                }
            });
            match image {
                // A file that is gone, or not an image, shows its description.
                Some(path) => img(path)
                    .max_w_full()
                    .rounded(zoomed(4.0))
                    .with_fallback(described)
                    .into_any_element(),
                None => described(),
            }
        }
    }
}

/// Selectable text in one font and color.
fn plain_text(text: &str, ctx: &Ctx, id: &str, family: SharedString, fill: Hsla) -> AnyElement {
    let run = TextRun {
        len: text.len(),
        font: font(family),
        color: fill,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    SelectableText::new(
        SharedString::from(id.to_owned()),
        ctx.next_order(),
        SharedString::from(text.to_owned()),
        vec![run],
        Vec::new(),
        Rc::clone(&ctx.on_link),
        ctx.selection,
    )
    .into_any_element()
}

/// A block of code, highlighted. The lines are numbered from `first_line` in a muted column of
/// their own, which is no part of the text that is selected or copied, when it is given.
pub(crate) fn render_code(
    language: Option<&str>,
    code: &str,
    first_line: Option<u32>,
    ctx: &Ctx,
    id: &str,
    cx: &App,
) -> AnyElement {
    let highlights = language
        .map(|language| code_highlights(language, code, cx))
        .unwrap_or_default();
    // Highlights are sorted and disjoint; the gaps keep the plain color.
    let mono = font(ctx.mono_font.clone());
    let plain = |len: usize| TextRun {
        len,
        font: mono.clone(),
        color: ctx.theme.foreground,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, style) in &highlights {
        if range.start < at || range.end > code.len() {
            continue;
        }
        if range.start > at {
            runs.push(plain(range.start - at));
        }
        let mut run = plain(range.len());
        if let Some(fill) = style.color {
            run.color = fill;
        }
        if let Some(weight) = style.font_weight {
            run.font.weight = weight;
        }
        if let Some(slant) = style.font_style {
            run.font.style = slant;
        }
        runs.push(run);
        at = range.end;
    }
    if at < code.len() {
        runs.push(plain(code.len() - at));
    }
    let text = div().whitespace_nowrap().child(SelectableText::new(
        SharedString::from(format!("{id}-text")),
        ctx.next_order(),
        SharedString::from(code.to_owned()),
        runs,
        Vec::new(),
        Rc::clone(&ctx.on_link),
        ctx.selection,
    ));
    let numbers = first_line.map(|first| {
        let lines = u32::try_from(code.lines().count().max(1)).unwrap_or(u32::MAX);
        v_flex()
            .flex_none()
            .items_end()
            .pr(zoomed(12.0))
            .font_family(ctx.mono_font.clone())
            .text_color(ctx.theme.muted_foreground.opacity(0.7))
            .children(
                (first..first.saturating_add(lines)).map(|number| div().child(number.to_string())),
            )
    });
    div()
        .id(SharedString::from(format!("{id}-code")))
        .w_full()
        .overflow_x_scroll()
        .p_3()
        .rounded(zoomed(6.0))
        .bg(ctx.code_background)
        .border_1()
        .border_color(ctx.theme.border)
        .text_size(zoomed(12.5))
        .line_height(zoomed(19.0))
        .child(h_flex().items_start().children(numbers).child(text))
        .into_any_element()
}

fn render_quote(
    alert: Option<&str>,
    blocks: &[Block],
    ctx: &Ctx,
    id: &str,
    cx: &App,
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
        .border_l(zoomed(3.0))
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
    cx: &App,
) -> AnyElement {
    let theme = &ctx.theme;
    let gutter: AnyElement = match (item.task, marker) {
        (Some(checked), _) => div()
            .mt(zoomed(4.0))
            .size(zoomed(14.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(zoomed(3.0))
            .border_1()
            .border_color(if checked { theme.primary } else { theme.border })
            .when(checked, |el| {
                el.bg(theme.primary).child(
                    Icon::new(IconName::Check)
                        .with_size(zoomed(11.0))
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
                .w(zoomed(22.0))
                .flex()
                .justify_end()
                .child(gutter),
        )
        .child(v_flex().flex_1().min_w_0().gap_1().children(blocks))
        .into_any_element()
}

/// Width of one column: its share of the table, by the longest text in
/// it, and the least it may shrink to, so that no word breaks apart.
struct ColumnWidth {
    share: f32,
    min: f32,
}

/// Room for one character of body text, a little generous for code.
const CHAR_WIDTH: f32 = 8.0;
/// Horizontal padding of a cell.
const CELL_PADDING: f32 = 24.0;

fn column_widths(header: &[Inline], rows: &[Vec<Inline>]) -> Vec<ColumnWidth> {
    let columns = header.len().max(1);
    let cells = |column: usize| {
        std::iter::once(header.get(column))
            .chain(rows.iter().map(move |row| row.get(column)))
            .flatten()
    };
    let measured: Vec<(usize, usize)> = (0..columns)
        .map(|column| {
            let longest = cells(column)
                .map(|cell| cell.text.chars().count())
                .max()
                .unwrap_or(0);
            let word = cells(column)
                .flat_map(|cell| cell.text.split_whitespace())
                .map(|word| word.chars().count())
                .max()
                .unwrap_or(0);
            (longest.clamp(4, 48), word.min(18))
        })
        .collect();
    #[expect(clippy::cast_precision_loss, reason = "small counts")]
    let as_f32 = |count: usize| count as f32;
    let total: f32 = measured.iter().map(|(longest, _)| as_f32(*longest)).sum();
    measured
        .iter()
        .map(|(longest, word)| ColumnWidth {
            share: as_f32(*longest) / total,
            min: as_f32(*word) * CHAR_WIDTH + CELL_PADDING,
        })
        .collect()
}

fn render_table(
    alignments: &[Align],
    header: &[Inline],
    rows: &[Vec<Inline>],
    ctx: &Ctx,
    id: &str,
) -> AnyElement {
    let theme = ctx.theme.clone();
    let widths = column_widths(header, rows);
    let columns = widths.len();
    let cell = |content: &Inline, column: usize, cell_id: String, bold: bool| {
        let align = alignments.get(column).copied().unwrap_or(Align::None);
        div()
            .w(relative(widths[column].share))
            .min_w(zoomed(widths[column].min))
            .px_3()
            .py_1p5()
            .when(column + 1 < columns, |el| {
                el.border_r_1().border_color(theme.border)
            })
            .map(|el| match align {
                Align::Center => el.text_center(),
                Align::Right => el.text_right(),
                Align::None | Align::Left => el,
            })
            .child(render_inline(
                content,
                ctx,
                &cell_id,
                bold.then_some(FontWeight::SEMIBOLD),
            ))
    };
    let empty = Inline::default();
    let row_of = |cells: &[Inline], key: &str, bold: bool| {
        h_flex().w_full().items_stretch().children(
            (0..columns)
                .map(|column| {
                    let content = cells.get(column).unwrap_or(&empty);
                    cell(content, column, format!("{id}-{key}-{column}"), bold)
                })
                .collect::<Vec<_>>(),
        )
    };
    let header_row = row_of(header, "h", true)
        .bg(ctx.code_background)
        .border_b_1()
        .border_color(theme.border);
    let body = rows
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            row_of(cells, &row.to_string(), false).when(row + 1 < rows.len(), |el| {
                el.border_b_1().border_color(theme.border)
            })
        })
        .collect::<Vec<_>>();
    v_flex()
        .w_full()
        .border_1()
        .border_color(theme.border)
        .rounded(zoomed(4.0))
        .overflow_hidden()
        .child(header_row)
        .children(body)
        .into_any_element()
}

/// Inline text with its styles as text runs; links open when clicked.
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
            background_color: None,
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
    let mut links: Vec<(Range<usize>, SharedString)> = Vec::new();
    let mut pills = Vec::new();
    let mut at = 0;
    for span in &content.spans {
        if span.range.start > at {
            runs.push(run(span.range.start - at, None));
        }
        runs.push(run(span.range.len(), Some(&span.style)));
        if let Some(url) = &span.style.link {
            links.push((span.range.clone(), SharedString::from(url.clone())));
        }
        if span.style.code {
            pills.push(span.range.clone());
        }
        at = span.range.end;
    }
    if at < content.text.len() {
        runs.push(run(content.text.len() - at, None));
    }
    if content.text.is_empty() {
        return div().into_any_element();
    }
    SelectableText::new(
        SharedString::from(id.to_owned()),
        ctx.next_order(),
        SharedString::from(content.text.clone()),
        runs,
        links,
        Rc::clone(&ctx.on_link),
        ctx.selection,
    )
    .pills(pills, ctx.code_background)
    .tint_links_on_hover(ctx.link.opacity(0.22))
    .on_link_hover(Rc::clone(&ctx.on_hover))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_get_github_anchors() {
        assert_eq!(slug("Keyboard shortcuts"), "keyboard-shortcuts");
        assert_eq!(slug("Build, run, test"), "build-run-test");
        assert_eq!(slug("Año nuevo"), "año-nuevo");
    }

    #[test]
    fn links_are_marked_by_what_they_open() {
        assert!(matches!(
            link_icon("http://localhost:4000"),
            Lucide::ExternalLink
        ));
        assert!(matches!(link_icon("mailto:me@example.com"), Lucide::Mail));
        assert!(matches!(link_icon("#setup"), Lucide::Hash));
        assert!(matches!(link_icon("docs/setup.md#top"), Lucide::FileText));
    }

    #[test]
    fn link_targets_are_decoded() {
        assert_eq!(percent_decode("my%20notes.md"), "my notes.md");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn only_a_file_inside_its_folder_is_found() {
        let outer = tempfile::tempdir().expect("folder");
        let dir = outer.path().join("ext");
        std::fs::create_dir_all(dir.join("assets")).expect("assets");
        std::fs::write(dir.join("assets/logo.png"), b"x").expect("file");
        std::fs::write(outer.path().join("secret.txt"), b"x").expect("file");
        assert!(contained_file(&dir, "assets/logo.png").is_some());
        assert!(contained_file(&dir, "./assets/logo.png").is_some());
        assert!(
            contained_file(&dir, "assets").is_none(),
            "a folder is no file"
        );
        assert!(contained_file(&dir, "missing.png").is_none());
        assert!(contained_file(&dir, "../secret.txt").is_none());
        let secret = outer.path().join("secret.txt");
        assert!(contained_file(&dir, &secret.to_string_lossy()).is_none());
        assert!(contained_file(Path::new(""), "assets/logo.png").is_none());
    }

    #[test]
    fn a_share_is_never_asked_about() {
        let dir = tempfile::tempdir().expect("folder");
        assert!(contained_file(dir.path(), "//host/share/logo.png").is_none());
        assert!(contained_file(dir.path(), r"\\host\share\logo.png").is_none());
    }

    #[test]
    fn an_image_of_an_extension_stays_in_its_folder() {
        let outer = tempfile::tempdir().expect("folder");
        let dir = outer.path().join("ext");
        std::fs::create_dir_all(&dir).expect("folder");
        std::fs::write(dir.join("my logo.png"), b"x").expect("file");
        std::fs::write(outer.path().join("secret.png"), b"x").expect("file");
        assert!(confined_image(&dir, "my%20logo.png?raw=1#top").is_some());
        assert!(confined_image(&dir, "../secret.png").is_none());
        assert!(confined_image(&dir, "%2e%2e/secret.png").is_none());
        assert!(confined_image(&dir, "file:///secret.png").is_none());
        assert!(confined_image(&dir, "//host/share/a.png").is_none());
        assert!(confined_image(&dir, "https://example.com/a.png").is_none());
        assert!(confined_image(&dir, "data:image/png;base64,AAAA").is_none());
        let secret = outer.path().join("secret.png");
        assert!(confined_image(&dir, &secret.to_string_lossy()).is_none());
    }

    #[test]
    fn images_are_found_next_to_the_document() {
        let base = Path::new("/docs");
        assert_eq!(
            local_image(base, "img/my%20shot.png?raw=true#top"),
            Some(PathBuf::from("/docs/img/my shot.png"))
        );
        assert_eq!(
            local_image(base, "../logo.svg"),
            Some(PathBuf::from("/docs/../logo.svg"))
        );
        // A drive letter is a drive on Windows only; elsewhere it is a folder of the root.
        let drive_path = if cfg!(windows) {
            "C:/pics/a.png"
        } else {
            "/C:/pics/a.png"
        };
        assert_eq!(
            local_image(base, "file:///C:/pics/a.png"),
            Some(PathBuf::from(drive_path))
        );
        assert_eq!(
            local_image(base, "file:///home/me/a.png"),
            Some(PathBuf::from("/home/me/a.png"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_path_on_another_computer_is_not_followed() {
        let base = Path::new("C:/docs");
        for url in [
            "%5C%5Chost.invalid%5Cshare%5Ca.png",
            r"\\host.invalid\share\a.png",
            "file:////host.invalid/share/a.png",
            "%5C%5C%3F%5CUNC%5Chost.invalid%5Cshare%5Ca.png",
        ] {
            assert_eq!(local_image(base, url), None, "{url}");
        }
        assert_eq!(local_path(base, "%5C%5Chost.invalid%5Cshare%5Ca.md"), None);
        // A document that is on a share finds what is next to it there.
        let share = Path::new(r"\\host.invalid\share\docs");
        assert_eq!(
            local_path(share, "a%20b.png"),
            Some(PathBuf::from(r"\\host.invalid\share\docs\a b.png"))
        );
    }

    #[test]
    fn a_path_of_this_computer_is_followed_with_its_escapes_undone() {
        let base = Path::new("/docs");
        assert_eq!(
            local_path(base, "a%20b.md"),
            Some(PathBuf::from("/docs/a b.md"))
        );
    }

    #[test]
    fn web_images_and_other_schemes_stay_as_their_description() {
        let base = Path::new("/docs");
        assert_eq!(local_image(base, "https://example.com/a.png"), None);
        assert_eq!(local_image(base, "//example.com/a.png"), None);
        assert_eq!(local_image(base, "data:image/png;base64,AAAA"), None);
        assert_eq!(local_image(base, ""), None);
    }

    #[test]
    fn wide_columns_get_more_room() {
        let cell = |text: &str| Inline {
            text: text.to_owned(),
            spans: Vec::new(),
        };
        let widths = column_widths(
            &[cell("Layer"), cell("Role")],
            &[vec![
                cell("Services"),
                cell("Binary entry point; wires everything together"),
            ]],
        );
        assert!(widths[1].share > widths[0].share * 3.0);
        assert!((widths.iter().map(|w| w.share).sum::<f32>() - 1.0).abs() < 1e-5);
        // "Services" keeps its letters on one line.
        assert!(widths[0].min >= 8.0 * CHAR_WIDTH);
    }
}
