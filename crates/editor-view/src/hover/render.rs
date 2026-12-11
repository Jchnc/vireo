//! The contents of the hover popup as elements: diagnostics, the signature
//! and the Markdown documentation, with selectable text and live links.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use vireo_markdown::{Align, Block, Inline, ListItem, Style};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Font, FontStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, StrikethroughStyle,
    Styled as _, TextRun, UnderlineStyle, div, font, px,
};
use vireo_ui::{ActiveVireoTheme as _, OnLink, SelectableText, color};

use super::Place;
use super::content::{Content, message_inline};
use crate::features::{Diagnostic, RelatedPlace, Severity, code_highlights};
use vireo_ui::zoom::zoomed;

/// Size of prose; code is a little smaller.
const TEXT_SIZE: f32 = 13.0;
const CODE_SIZE: f32 = 12.5;
const SMALL_SIZE: f32 = 11.5;
/// Gap between blocks and between sections.
const GAP: f32 = 8.0;

/// Starts the target of the link that asks to explain a diagnostic of the popup, followed by the
/// diagnostic's index among them.
const EXPLAIN_TARGET: &str = "vireo-explain:";

/// Height of the foot of the popup, which holds the way to the definition.
pub(crate) const FOOTER_HEIGHT: f32 = 34.0;

/// The target of the button that goes to where the hovered symbol is defined.
pub(crate) const DEFINITION_TARGET: &str = "vireo-definition:";

/// Where the button that goes to the definition keeps its id, clear of the ids of the diagnostics'
/// buttons.
const DEFINITION_CHIP: usize = 900_000;

/// The index of the diagnostic that the link `target` asks to explain.
pub(crate) fn explain_index(target: &str) -> Option<usize> {
    target.strip_prefix(EXPLAIN_TARGET)?.parse().ok()
}

/// Starts the target of the link that applies a fix of a diagnostic of the popup, followed by the
/// diagnostic's index and the fix's, apart by a colon.
const FIX_TARGET: &str = "vireo-fix:";

/// The diagnostic and the fix among its own that the link `target` asks to apply.
pub(crate) fn fix_index(target: &str) -> Option<(usize, usize)> {
    let (diagnostic, fix) = target.strip_prefix(FIX_TARGET)?.split_once(':')?;
    Some((diagnostic.parse().ok()?, fix.parse().ok()?))
}

/// Whether `target` is one the popup keeps for its own buttons.
///
/// Text of a diagnostic or of a documentation page may carry any link, so a link that spells one of
/// these would act as the button when clicked, applying a fix or opening a definition on its own.
fn is_reserved(target: &str) -> bool {
    target
        .trim_start()
        .get(..6)
        .is_some_and(|start| start.eq_ignore_ascii_case("vireo-"))
}

/// The links of a text, without those that spell a target the popup keeps for its own buttons.
fn openable(links: Vec<(Range<usize>, SharedString)>) -> Vec<(Range<usize>, SharedString)> {
    links
        .into_iter()
        .filter(|(_, target)| !is_reserved(target))
        .collect()
}

/// The color a plain label is drawn in.
#[derive(Clone, Copy)]
pub(crate) enum Tone {
    Text,
    Muted,
}

/// Colors, fonts and callbacks for one popup, gathered once per frame.
pub(crate) struct Painter {
    /// Names the popup in the ids of its text, so two popups can be up together.
    scope: &'static str,
    ui_font: SharedString,
    mono_font: Font,
    text: Hsla,
    muted: Hsla,
    border: Hsla,
    code_background: Hsla,
    link: Hsla,
    selection: Hsla,
    error: Hsla,
    warning: Hsla,
    info: Hsla,
    success: Hsla,
    accent: Hsla,
    /// Reading order of the next piece of text, for selection.
    order: Cell<u64>,
    on_link: OnLink,
}

impl Painter {
    /// `mono_font` is the font of the code in the popup, which is the editor's.
    pub(crate) fn new(scope: &'static str, mono_font: Font, on_link: OnLink, cx: &App) -> Self {
        let theme = cx.theme();
        let colors = &cx.vireo_theme().colors;
        let to_hsla = |value| Hsla::from(color(value));
        Self {
            scope,
            ui_font: theme.font_family.clone(),
            mono_font,
            text: theme.popover_foreground,
            muted: theme.muted_foreground,
            border: theme.border,
            code_background: to_hsla(colors.surface),
            link: to_hsla(colors.accent),
            selection: to_hsla(colors.selection),
            error: to_hsla(colors.error),
            warning: to_hsla(colors.warning),
            info: to_hsla(colors.info),
            success: to_hsla(colors.success),
            accent: to_hsla(colors.accent),
            order: Cell::new(0),
            on_link,
        }
    }

    /// One selectable run of plain text.
    pub(crate) fn label(
        &self,
        text: &str,
        tone: Tone,
        weight: FontWeight,
        mono: bool,
    ) -> AnyElement {
        let mut run_font = if mono {
            self.mono_font.clone()
        } else {
            font(self.ui_font.clone())
        };
        run_font.weight = weight;
        let run = TextRun {
            len: text.len(),
            font: run_font,
            color: match tone {
                Tone::Text => self.text,
                Tone::Muted => self.muted,
            },
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.text_element(text, vec![run], Vec::new(), false)
    }

    fn next_order(&self) -> u64 {
        let order = self.order.get();
        self.order.set(order + 1);
        order
    }

    fn severity(&self, severity: Severity) -> (IconName, Hsla) {
        match severity {
            Severity::Error => (IconName::CircleX, self.error),
            Severity::Warning => (IconName::TriangleAlert, self.warning),
            Severity::Information | Severity::Hint => (IconName::Info, self.info),
        }
    }

    /// The popup's sections, separated by hairlines: diagnostics first,
    /// then the signature, then the documentation.
    pub(crate) fn sections(
        &self,
        diagnostics: &[Diagnostic],
        content: &Content,
        cx: &App,
    ) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        if !diagnostics.is_empty() {
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(zoomed(GAP))
                    .children(
                        diagnostics
                            .iter()
                            .enumerate()
                            .map(|(index, diagnostic)| self.diagnostic(index, diagnostic)),
                    )
                    .into_any_element(),
            );
        }
        let mut group: Vec<AnyElement> = Vec::new();
        if let Some(path) = &content.path {
            group.push(self.small(path, true));
        }
        // A divider in the text starts a section of its own.
        for block in &content.blocks {
            if matches!(block, Block::Rule { .. }) {
                Self::push_group(&mut out, std::mem::take(&mut group));
            } else {
                group.push(self.block(block, cx));
            }
        }
        Self::push_group(&mut out, group);
        if let Some(footer) = &content.footer {
            out.push(self.small(footer, true));
        }
        let mut spaced = Vec::with_capacity(out.len() * 2);
        for (index, section) in out.into_iter().enumerate() {
            if index > 0 {
                spaced.push(self.divider());
            }
            spaced.push(section);
        }
        spaced
    }

    /// The foot of the popup, which stays in view while the rest scrolls: a way
    /// to go to where the symbol is defined, with the place named.
    pub(crate) fn definition_footer(&self, place: &Place) -> AnyElement {
        let links = [(
            0..place.label.len(),
            SharedString::from(place.target.clone()),
        )];
        div()
            .flex_none()
            .h(zoomed(FOOTER_HEIGHT))
            .px(zoomed(12.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(zoomed(12.0))
            .border_t_1()
            .border_color(self.border)
            .child(self.chip(
                (self.scope, DEFINITION_CHIP),
                Lucide::CornerDownRight,
                "Go to definition",
                DEFINITION_TARGET.to_owned(),
            ))
            .child(
                div()
                    .min_w_0()
                    .overflow_x_hidden()
                    .child(self.linked_line(&place.label, &links)),
            )
            .into_any_element()
    }

    fn push_group(out: &mut Vec<AnyElement>, group: Vec<AnyElement>) {
        if !group.is_empty() {
            out.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(zoomed(GAP))
                    .children(group)
                    .into_any_element(),
            );
        }
    }

    fn divider(&self) -> AnyElement {
        div().h(px(1.0)).w_full().bg(self.border).into_any_element()
    }

    /// One line of small muted text.
    fn small(&self, text: &str, mono: bool) -> AnyElement {
        let face = if mono {
            self.mono_font.clone()
        } else {
            font(self.ui_font.clone())
        };
        let run = TextRun {
            len: text.len(),
            font: face,
            color: self.muted,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        div()
            .text_size(zoomed(SMALL_SIZE))
            .line_height(zoomed(SMALL_SIZE * 1.5))
            .child(self.text_element(text, vec![run], Vec::new(), false))
            .into_any_element()
    }

    fn text_element(
        &self,
        text: &str,
        runs: Vec<TextRun>,
        links: Vec<(Range<usize>, SharedString)>,
        underline: bool,
    ) -> AnyElement {
        self.pill_element(text, runs, links, Vec::new(), underline)
    }

    /// Selectable text with `pills`, ranges drawn as inline code.
    fn pill_element(
        &self,
        text: &str,
        runs: Vec<TextRun>,
        links: Vec<(Range<usize>, SharedString)>,
        pills: Vec<Range<usize>>,
        underline: bool,
    ) -> AnyElement {
        let links = openable(links);
        let order = self.next_order();
        let element = SelectableText::new(
            (self.scope, order),
            order,
            SharedString::from(text.to_owned()),
            runs,
            links,
            Rc::clone(&self.on_link),
            self.selection,
        )
        .pills(pills, self.code_background);
        if underline {
            element
                .underline_links_on_hover(self.link)
                .into_any_element()
        } else {
            element.into_any_element()
        }
    }

    // ---- diagnostics ----

    fn diagnostic(&self, index: usize, diagnostic: &Diagnostic) -> AnyElement {
        let (icon, tone) = self.severity(diagnostic.severity);
        let mut origin = String::new();
        let mut links = Vec::new();
        if let Some(source) = &diagnostic.source {
            origin.push_str(source);
        }
        if let Some(code) = &diagnostic.code {
            let wrap = !origin.is_empty();
            if wrap {
                origin.push('(');
            }
            let start = origin.len();
            origin.push_str(code);
            if let Some(url) = &diagnostic.code_url {
                links.push((start..origin.len(), SharedString::from(url.clone())));
            }
            if wrap {
                origin.push(')');
            }
        }
        let message = message_inline(&diagnostic.message);
        let details = &diagnostic.details;
        div()
            .flex()
            .items_start()
            .gap(zoomed(8.0))
            .child(
                div()
                    .flex_none()
                    .mt(zoomed(3.0))
                    .child(Icon::new(icon).with_size(zoomed(14.0)).text_color(tone)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(zoomed(2.0))
                    .child(self.inline(&message, None, false))
                    .when(!origin.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(zoomed(8.0))
                                .child(self.linked_line(&origin, &links))
                                .when(diagnostic.code.is_some(), |row| {
                                    row.child(self.explain_button(index))
                                }),
                        )
                    })
                    .children(
                        details
                            .related
                            .iter()
                            .map(|related| self.related_line(related)),
                    )
                    .children(details.notes.iter().map(|note| self.note_line(note)))
                    .when(!details.fixes.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(zoomed(4.0))
                                .mt(zoomed(4.0))
                                .children(
                                    details
                                        .fixes
                                        .iter()
                                        .enumerate()
                                        .map(|(fix, item)| self.fix_row(index, fix, &item.title)),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// One line of small muted text in which the `links` ranges are in the link color.
    fn linked_line(&self, text: &str, links: &[(Range<usize>, SharedString)]) -> AnyElement {
        let run = |len: usize, fill: Hsla| TextRun {
            len,
            font: font(self.ui_font.clone()),
            color: fill,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        div()
            .text_size(zoomed(12.0))
            .line_height(zoomed(17.0))
            .child(self.text_element(
                text,
                origin_runs(text, links, run, self.muted, self.link),
                links.to_vec(),
                true,
            ))
            .into_any_element()
    }

    /// Another place a diagnostic points at: what is said there, and a link to it.
    fn related_line(&self, related: &RelatedPlace) -> AnyElement {
        let text = format!("{}  {}", related.message, related.place);
        let links = [(
            related.message.len() + 2..text.len(),
            SharedString::from(related.target.clone()),
        )];
        self.linked_line(&text, &links)
    }

    /// A remark of the tool, such as `help: consider borrowing here`.
    fn note_line(&self, note: &str) -> AnyElement {
        div()
            .text_size(zoomed(12.0))
            .line_height(zoomed(17.0))
            .child(self.inline(&message_inline(note), None, false))
            .into_any_element()
    }

    /// A suggested change, with the button that makes it.
    fn fix_row(&self, diagnostic: usize, fix: usize, title: &str) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(zoomed(8.0))
            .child(
                div()
                    .min_w_0()
                    .text_size(zoomed(12.0))
                    .line_height(zoomed(17.0))
                    .child(self.inline(&message_inline(title), None, false)),
            )
            .child(self.chip(
                (self.scope, 1000 + diagnostic * 100 + fix),
                Lucide::Check,
                "Apply",
                format!("{FIX_TARGET}{diagnostic}:{fix}"),
            ))
            .into_any_element()
    }

    /// The small button that asks for the explanation of a diagnostic's code.
    fn explain_button(&self, index: usize) -> AnyElement {
        self.chip(
            (self.scope, index),
            Lucide::Lightbulb,
            "Explain",
            format!("{EXPLAIN_TARGET}{index}"),
        )
    }

    /// A small tinted button with an icon that follows the link `target` when clicked.
    fn chip(
        &self,
        id: (&'static str, usize),
        icon: Lucide,
        label: &'static str,
        target: String,
    ) -> AnyElement {
        let on_link = Rc::clone(&self.on_link);
        let tint = self.link;
        div()
            .id(id)
            .flex_none()
            .flex()
            .items_center()
            .gap(zoomed(4.0))
            .h(zoomed(20.0))
            .px(zoomed(7.0))
            .rounded(zoomed(5.0))
            .cursor_pointer()
            .text_size(zoomed(11.5))
            .text_color(tint)
            .bg(tint.opacity(0.1))
            .hover(move |style| style.bg(tint.opacity(0.2)))
            .active(move |style| style.bg(tint.opacity(0.28)))
            .child(Icon::new(icon).with_size(zoomed(12.0)).text_color(tint))
            .child(label)
            .on_click(move |_, window, cx| on_link(&target, window, cx))
            .into_any_element()
    }

    // ---- blocks ----

    fn block(&self, block: &Block, cx: &App) -> AnyElement {
        match block {
            Block::Heading { level, content, .. } => {
                let size = match level {
                    1 => 15.0,
                    2 => 14.0,
                    _ => TEXT_SIZE,
                };
                div()
                    .text_size(zoomed(size))
                    .line_height(zoomed(size * 1.4))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(*level >= 5, |el| el.text_color(self.muted))
                    .child(self.inline(content, Some(FontWeight::SEMIBOLD), true))
                    .into_any_element()
            }
            Block::Paragraph { content, .. } => self.inline(content, None, true),
            Block::Code { language, code, .. } => self.code(language.as_deref(), code, cx),
            Block::Quote { alert, blocks, .. } => self.quote(alert.as_deref(), blocks, cx),
            Block::List { start, items, .. } => div()
                .flex()
                .flex_col()
                .gap(zoomed(4.0))
                .children(items.iter().enumerate().map(|(index, item)| {
                    let number = start.map(|start| start + index as u64);
                    self.item(item, number, cx)
                }))
                .into_any_element(),
            Block::Table {
                alignments,
                header,
                rows,
                ..
            } => self.table(alignments, header, rows),
            Block::Rule { .. } => self.divider(),
            Block::Html { html, .. } => self.plain_block(html),
            Block::Image { url, alt, .. } => self.image(url, alt),
        }
    }

    /// Raw source shown as muted code.
    fn plain_block(&self, text: &str) -> AnyElement {
        let run = TextRun {
            len: text.len(),
            font: self.mono_font.clone(),
            color: self.muted,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        div()
            .px(zoomed(10.0))
            .py(zoomed(6.0))
            .rounded(zoomed(6.0))
            .bg(self.code_background)
            .text_size(zoomed(CODE_SIZE))
            .child(self.text_element(text, vec![run], Vec::new(), false))
            .into_any_element()
    }

    /// An image shown by its description, which opens the image.
    fn image(&self, url: &str, alt: &str) -> AnyElement {
        let label = if alt.is_empty() { url } else { alt };
        let run = TextRun {
            len: label.len(),
            font: font(self.ui_font.clone()),
            color: self.link,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let links = vec![(0..label.len(), SharedString::from(url.to_owned()))];
        self.text_element(label, vec![run], links, true)
    }

    fn code(&self, language: Option<&str>, code: &str, cx: &App) -> AnyElement {
        let highlights = language
            .map(|language| code_highlights(language, code, cx))
            .unwrap_or_default();
        let runs = self.code_runs(code, &highlights);
        // Long lines wrap at the popup's width, where they would otherwise be
        // cut off with no way to read the rest.
        div()
            .w_full()
            .px(zoomed(10.0))
            .py(zoomed(8.0))
            .rounded(zoomed(6.0))
            .bg(self.code_background)
            .text_size(zoomed(CODE_SIZE))
            .line_height(zoomed(CODE_SIZE * 1.5))
            .whitespace_normal()
            .child(self.text_element(code, runs, Vec::new(), false))
            .into_any_element()
    }

    /// Runs covering all of `code`: highlighted where `highlights` say so
    /// and in the plain color elsewhere.
    fn code_runs(
        &self,
        code: &str,
        highlights: &[(Range<usize>, vireo_ui::gpui::HighlightStyle)],
    ) -> Vec<TextRun> {
        let mono = self.mono_font.clone();
        let plain = |len: usize| TextRun {
            len,
            font: mono.clone(),
            color: self.text,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let mut runs = Vec::new();
        let mut at = 0;
        for (range, style) in highlights {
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
        runs
    }

    fn quote(&self, alert: Option<&str>, blocks: &[Block], cx: &App) -> AnyElement {
        let tone = alert.and_then(|kind| match kind {
            "note" => Some(self.info),
            "tip" => Some(self.success),
            "important" => Some(self.accent),
            "warning" => Some(self.warning),
            "caution" => Some(self.error),
            _ => None,
        });
        div()
            .flex()
            .flex_col()
            .gap(zoomed(6.0))
            .pl(zoomed(10.0))
            .border_l(zoomed(3.0))
            .border_color(tone.unwrap_or(self.border))
            .when(tone.is_none(), |el| el.text_color(self.muted))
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
            .children(blocks.iter().map(|block| self.block(block, cx)))
            .into_any_element()
    }

    fn item(&self, item: &ListItem, number: Option<u64>, cx: &App) -> AnyElement {
        let marker: AnyElement = match (item.task, number) {
            (Some(checked), _) => div()
                .mt(zoomed(3.0))
                .size(zoomed(13.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(zoomed(3.0))
                .border_1()
                .border_color(if checked { self.accent } else { self.border })
                .when(checked, |el| {
                    el.bg(self.accent)
                        .child(Icon::new(IconName::Check).with_size(zoomed(10.0)))
                })
                .into_any_element(),
            (None, Some(number)) => div()
                .text_color(self.muted)
                .child(format!("{number}."))
                .into_any_element(),
            (None, None) => div()
                .text_color(self.muted)
                .child("\u{2022}")
                .into_any_element(),
        };
        div()
            .flex()
            .items_start()
            .gap(zoomed(6.0))
            .child(
                div()
                    .flex_none()
                    .w(zoomed(20.0))
                    .flex()
                    .justify_end()
                    .child(marker),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(zoomed(4.0))
                    .children(item.blocks.iter().map(|block| self.block(block, cx))),
            )
            .into_any_element()
    }

    fn table(&self, alignments: &[Align], header: &[Inline], rows: &[Vec<Inline>]) -> AnyElement {
        let columns = header.len().max(1);
        let empty = Inline::default();
        let row = |cells: &[Inline], bold: bool| {
            div().flex().w_full().children((0..columns).map(|column| {
                let align = alignments.get(column).copied().unwrap_or(Align::None);
                div()
                    .flex_1()
                    .min_w(zoomed(48.0))
                    .px(zoomed(8.0))
                    .py(zoomed(4.0))
                    .when(column + 1 < columns, |el| {
                        el.border_r_1().border_color(self.border)
                    })
                    .map(|el| match align {
                        Align::Center => el.text_center(),
                        Align::Right => el.text_right(),
                        Align::None | Align::Left => el,
                    })
                    .child(self.inline(
                        cells.get(column).unwrap_or(&empty),
                        bold.then_some(FontWeight::SEMIBOLD),
                        true,
                    ))
            }))
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .border_1()
            .border_color(self.border)
            .rounded(zoomed(6.0))
            .overflow_hidden()
            .child(
                row(header, true)
                    .bg(self.code_background)
                    .border_b_1()
                    .border_color(self.border),
            )
            .children(rows.iter().enumerate().map(|(index, cells)| {
                row(cells, false).when(index + 1 < rows.len(), |el| {
                    el.border_b_1().border_color(self.border)
                })
            }))
            .into_any_element()
    }

    /// Inline text with its styles as text runs; links open when clicked.
    fn inline(&self, content: &Inline, weight: Option<FontWeight>, underline: bool) -> AnyElement {
        if content.text.is_empty() {
            return div().into_any_element();
        }
        let base = weight.unwrap_or(FontWeight::NORMAL);
        let run = |len: usize, style: Option<&Style>| {
            let style = style.cloned().unwrap_or_default();
            let mut run_font = if style.code {
                self.mono_font.clone()
            } else {
                font(self.ui_font.clone())
            };
            run_font.weight = if style.bold {
                FontWeight::SEMIBOLD
            } else {
                base
            };
            if style.italic {
                run_font.style = FontStyle::Italic;
            }
            TextRun {
                len,
                font: run_font,
                color: if style.link.is_some() {
                    self.link
                } else {
                    self.text
                },
                background_color: None,
                underline: (style.link.is_some() && !underline).then_some(UnderlineStyle {
                    color: Some(self.link.opacity(0.5)),
                    thickness: px(1.0),
                    wavy: false,
                }),
                strikethrough: style.strikethrough.then_some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(self.text),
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
            if span.style.code {
                pills.push(span.range.clone());
            }
            if let Some(url) = &span.style.link {
                links.push((span.range.clone(), SharedString::from(url.clone())));
            }
            at = span.range.end;
        }
        if at < content.text.len() {
            runs.push(run(content.text.len() - at, None));
        }
        self.pill_element(&content.text, runs, links, pills, underline)
    }
}

/// Runs for the origin of a diagnostic: muted, with the linked part in the
/// link color.
fn origin_runs(
    origin: &str,
    links: &[(Range<usize>, SharedString)],
    run: impl Fn(usize, Hsla) -> TextRun,
    muted: Hsla,
    link: Hsla,
) -> Vec<TextRun> {
    let mut runs = Vec::new();
    let mut at = 0;
    for (range, _) in links {
        if range.start > at {
            runs.push(run(range.start - at, muted));
        }
        runs.push(run(range.len(), link));
        at = range.end;
    }
    if at < origin.len() {
        runs.push(run(origin.len() - at, muted));
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fix_link_names_its_diagnostic_and_fix() {
        assert_eq!(fix_index(&format!("{FIX_TARGET}2:1")), Some((2, 1)));
        assert_eq!(fix_index(&format!("{FIX_TARGET}2")), None);
        assert_eq!(fix_index("https://example.com"), None);
    }

    #[test]
    fn a_link_in_the_text_cannot_spell_a_target_of_the_popup() {
        let link = |target: &str| (0..1, SharedString::from(target.to_owned()));
        let links = openable(vec![
            link("https://example.com"),
            link(&format!("{FIX_TARGET}0:0")),
            link("  Vireo-Explain:1"),
            link(DEFINITION_TARGET),
        ]);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].1.as_ref(), "https://example.com");
    }

    #[test]
    fn the_explain_link_names_its_diagnostic() {
        assert_eq!(explain_index(&format!("{EXPLAIN_TARGET}2")), Some(2));
        assert_eq!(explain_index("https://example.com"), None);
        assert_eq!(explain_index(EXPLAIN_TARGET), None);
    }
}
