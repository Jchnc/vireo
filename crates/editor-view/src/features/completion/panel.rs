//! The panel beside the completion menu: the whole signature of the item
//! selected in the list, in the code font and wrapped, and what is written
//! about it, as Markdown when it is.

use std::rc::Rc;

use vireo_markdown::{Block, Inline};
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use vireo_ui::gpui::{
    Anchor, AnyElement, ClipboardItem, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, anchored, div, point, px,
};
use vireo_ui::overlay::overlay;
use vireo_ui::swatch;
use vireo_ui::{OnLink, popup_scrollbar};

use super::insert::preview;
use super::layout::PanelPlace;
use super::{Completion, CompletionDocs, CompletionKind};
use crate::hover::{Content, Painter};
use crate::popup::card;
use crate::view::EditorView;
use vireo_ui::zoom::{self, zoomed};

/// Height of the row above the panel's text, with the kind and the copy button.
const HEADER_HEIGHT: f32 = 30.0;

/// The signature of `item`: the label, then the detail when it adds
/// something. A detail that opens with a bracket continues the label, as in
/// `push` followed by `(value: T)`; any other starts after a space.
pub(super) fn signature(item: &Completion) -> String {
    let Some(detail) = item
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|detail| !detail.is_empty() && *detail != item.label)
    else {
        return item.label.clone();
    };
    let joined = detail.starts_with(['(', '<', '[', ':']);
    format!("{}{}{detail}", item.label, if joined { "" } else { " " })
}

/// The documentation as blocks: Markdown as it is read, plain text as the
/// paragraphs it is written in. `None` when there is nothing to show.
fn docs_blocks(docs: &CompletionDocs) -> Option<Vec<Block>> {
    let text = docs.text().trim();
    if text.is_empty() {
        return None;
    }
    let blocks = match docs {
        CompletionDocs::Markdown(_) => Content::parse(text).blocks,
        CompletionDocs::Plain(_) => text
            .split("\n\n")
            .map(str::trim)
            .filter(|paragraph| !paragraph.is_empty())
            .map(|paragraph| Block::Paragraph {
                content: Inline {
                    text: paragraph.to_owned(),
                    spans: Vec::new(),
                },
                line: 0,
            })
            .collect(),
    };
    (!blocks.is_empty()).then_some(blocks)
}

/// What the panel shows as the code of `item`: its signature, or, for a
/// snippet, the text it inserts, with its places to type holding their
/// default text and its tabs written as the `unit` of the file's indentation.
fn headline(item: &Completion, unit: &str) -> String {
    if matches!(item.kind, CompletionKind::Snippet | CompletionKind::Emmet) {
        preview(item, unit).trim_end().to_owned()
    } else {
        signature(item)
    }
}

/// The paragraph that tells what a snippet is for, when its detail says.
fn description(item: &Completion) -> Option<Block> {
    let text = item.detail.as_deref()?.trim();
    (item.kind == CompletionKind::Snippet && !text.is_empty() && text != item.label).then(|| {
        Block::Paragraph {
            content: Inline {
                text: text.to_owned(),
                spans: Vec::new(),
            },
            line: 0,
        }
    })
}

/// What the panel says about `item`: its signature as code of `language`,
/// then its documentation under a divider. A snippet has what it does,
/// when that is said, above the text it inserts, indented with `unit`.
pub(super) fn content(item: &Completion, language: Option<&str>, unit: &str) -> Content {
    let mut blocks: Vec<Block> = description(item).into_iter().collect();
    blocks.push(Block::Code {
        language: language.map(str::to_owned),
        code: headline(item, unit),
        line: 0,
    });
    if let Some(docs) = item.documentation.as_ref().and_then(docs_blocks) {
        blocks.push(Block::Rule { line: 0 });
        blocks.extend(docs);
    }
    Content {
        path: None,
        blocks,
        footer: None,
    }
}

impl CompletionKind {
    /// The name shown above the panel.
    fn label(self) -> &'static str {
        match self {
            Self::Function => "Function",
            Self::Type => "Type",
            Self::Variable => "Variable",
            Self::Constant => "Constant",
            Self::Color => "Color",
            Self::Keyword => "Keyword",
            Self::Module => "Module",
            Self::Property => "Property",
            Self::Snippet => "Snippet",
            Self::Emmet => "Emmet abbreviation",
            Self::File => "File",
            Self::Line => "Line",
            Self::Action => "Code action",
            Self::Other => "Suggestion",
        }
    }

    /// The icon of the kind, in the menu and above the panel.
    pub(super) fn icon(self) -> IconName {
        match self {
            Self::Function => IconName::SquareFunction,
            Self::Type => IconName::Boxes,
            Self::Variable => IconName::Variable,
            Self::Constant => IconName::Hash,
            Self::Color => IconName::Palette,
            Self::Keyword => IconName::Code,
            Self::Module => IconName::Package,
            Self::Property => IconName::Wrench,
            Self::Snippet => IconName::TextCursorInput,
            Self::Emmet => IconName::Zap,
            Self::File => IconName::FileText,
            Self::Line => IconName::TextAlignStart,
            Self::Action => IconName::Lightbulb,
            Self::Other => IconName::Braces,
        }
    }
}

impl EditorView {
    /// The panel for the selected item, placed at `place`; `tint` is the
    /// color of the kind's icon.
    pub(super) fn render_panel(
        &mut self,
        place: PanelPlace,
        tint: Option<Hsla>,
        cx: &mut vireo_ui::gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.features.menu.as_ref()?;
        let item = menu.selected_item()?;
        // Each item has a card of its own, so that none inherits another's
        // text selection.
        let card_id = ("completion-panel", menu.selected_index()?);
        let language = self
            .language()
            .map(|language| language.name().to_lowercase());
        let unit = self.indent_unit();
        let content = content(item, language.as_deref(), &unit);
        let (kind, copied) = (item.kind, headline(item, &unit));
        let swatch = super::swatch_of(item);
        let scroll = menu.panel_scroll.clone();
        let muted = cx.theme().muted_foreground;

        let view = cx.entity().downgrade();
        let on_link: OnLink = Rc::new(move |target, window, cx| {
            let _ = view.update(cx, |this, cx| this.open_link(target, window, cx));
        });
        let sections = Painter::new("completion-panel", self.code_font(cx), on_link, cx).sections(
            &[],
            &content,
            cx,
        );

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(zoomed(8.0))
            .h(zoomed(HEADER_HEIGHT))
            .pl(zoomed(12.0))
            .pr(zoomed(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(zoomed(6.0))
                    .text_size(zoomed(11.5))
                    .text_color(muted)
                    .child(match swatch {
                        Some(color) => swatch::dot_in(13.0, 9.0, color).into_any_element(),
                        None => Icon::new(kind.icon())
                            .with_size(zoomed(13.0))
                            .text_color(tint.unwrap_or(muted))
                            .into_any_element(),
                    })
                    .child(kind.label()),
            )
            .child(
                IconButton::new("completion-copy", IconName::Copy)
                    .row()
                    .tooltip(
                        if matches!(kind, CompletionKind::Snippet | CompletionKind::Emmet) {
                            "Copy snippet"
                        } else {
                            "Copy signature"
                        },
                    )
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                    }),
            );
        // The card's border takes a pixel on each side.
        let body_height = place.max_height - zoom::scale(HEADER_HEIGHT) - 2.0;
        let body = div()
            .id("completion-panel-scroll")
            .track_scroll(&scroll)
            .overflow_y_scroll()
            .max_h(px(body_height))
            .px(zoomed(12.0))
            .pb(zoomed(10.0))
            .flex()
            .flex_col()
            .gap(zoomed(8.0))
            .children(sections);
        let anchor = if place.grows_up {
            Anchor::BottomLeft
        } else {
            Anchor::TopLeft
        };
        Some(
            overlay(
                anchored()
                    .position(point(px(place.x), px(place.y)))
                    .anchor(anchor)
                    .snap_to_window_with_margin(zoomed(8.0)),
                card(card_id, cx)
                    .w(px(place.width))
                    .max_h(px(place.max_height))
                    .child(header)
                    // The bar is over the text only, not the header.
                    .child(
                        div()
                            .relative()
                            .child(body)
                            .child(popup_scrollbar("completion-panel-bar", &scroll)),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, detail: Option<&str>, docs: Option<CompletionDocs>) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: detail.map(str::to_owned),
            documentation: docs,
            kind: CompletionKind::Function,
            filter_text: label.to_owned(),
            insert_text: label.to_owned(),
            replace: 0..0,
            stops: Vec::new(),
            additional_edits: Vec::new(),
            resolve: None,
            preselect: false,
        }
    }

    #[test]
    fn a_detail_continues_a_label_at_a_bracket_and_follows_it_otherwise() {
        assert_eq!(
            signature(&item("push", Some("(value: T)"), None)),
            "push(value: T)"
        );
        assert_eq!(
            signature(&item("map", Some("<U>(f: F)"), None)),
            "map<U>(f: F)"
        );
        assert_eq!(signature(&item("len", Some("usize"), None)), "len usize");
        assert_eq!(signature(&item("len", None, None)), "len");
        // A detail that only repeats the label, or says nothing, adds nothing.
        assert_eq!(signature(&item("len", Some("len"), None)), "len");
        assert_eq!(signature(&item("len", Some("  "), None)), "len");
    }

    #[test]
    fn the_signature_is_the_first_block_as_code_of_the_language() {
        let content = content(&item("len", Some("usize"), None), Some("rust"), "  ");
        assert_eq!(
            content.blocks,
            [Block::Code {
                language: Some("rust".to_owned()),
                code: "len usize".to_owned(),
                line: 0
            }]
        );
    }

    #[test]
    fn a_snippet_shows_what_it_inserts_under_what_it_is_for() {
        let mut snippet = item("for", Some("Loop over items"), None);
        snippet.kind = CompletionKind::Snippet;
        snippet.insert_text = "for item in items {\n\t\n}\n".to_owned();
        let content = content(&snippet, Some("rust"), "\t");
        assert!(matches!(
            &content.blocks[0],
            Block::Paragraph { content, .. } if content.text == "Loop over items"
        ));
        assert!(matches!(
            &content.blocks[1],
            Block::Code { code, .. } if code == "for item in items {\n\t\n}"
        ));
        assert_eq!(content.blocks.len(), 2);
        // Without a description, the code alone; a detail that repeats the
        // label says nothing.
        for detail in [None, Some("for")] {
            snippet.detail = detail.map(str::to_owned);
            assert_eq!(super::content(&snippet, None, "\t").blocks.len(), 1);
        }
    }

    #[test]
    fn a_snippet_is_shown_indented_the_way_it_will_be_inserted() {
        let mut snippet = item("ul>li", None, None);
        snippet.kind = CompletionKind::Emmet;
        snippet.insert_text = "<ul>\n\t<li></li>\n</ul>".to_owned();
        let shown = |unit| match &content(&snippet, Some("html"), unit).blocks[0] {
            Block::Code { code, .. } => code.clone(),
            other => panic!("not code: {other:?}"),
        };
        assert_eq!(shown("  "), "<ul>\n  <li></li>\n</ul>");
        assert_eq!(shown("\t"), "<ul>\n\t<li></li>\n</ul>");
        assert_eq!(headline(&snippet, "    "), "<ul>\n    <li></li>\n</ul>");
    }

    #[test]
    fn markdown_documentation_follows_the_signature_under_a_divider() {
        let docs = CompletionDocs::Markdown("Returns the *length*.\n\n- one\n- two".to_owned());
        let content = content(&item("len", None, Some(docs)), None, "  ");
        assert!(matches!(content.blocks[0], Block::Code { .. }));
        assert!(matches!(content.blocks[1], Block::Rule { .. }));
        assert!(matches!(content.blocks[2], Block::Paragraph { .. }));
        assert!(matches!(content.blocks[3], Block::List { .. }));
        assert!(content.has_docs());
    }

    #[test]
    fn plain_documentation_is_not_read_as_markdown() {
        let docs = CompletionDocs::Plain("a_b_c *not bold*\n\nsecond".to_owned());
        let content = content(&item("x", None, Some(docs)), None, "  ");
        let paragraphs: Vec<&str> = content
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Paragraph { content, .. } => Some(content.text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(paragraphs, ["a_b_c *not bold*", "second"]);
        assert!(content.blocks.iter().all(|block| match block {
            Block::Paragraph { content, .. } => content.spans.is_empty(),
            _ => true,
        }));
    }

    #[test]
    fn empty_documentation_adds_nothing() {
        for docs in [
            CompletionDocs::Markdown("  \n".to_owned()),
            CompletionDocs::Plain(String::new()),
        ] {
            let content = content(&item("x", None, Some(docs)), None, "  ");
            assert_eq!(content.blocks.len(), 1);
        }
    }
}
