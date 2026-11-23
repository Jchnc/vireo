//! Hover text taken apart into the pieces the popup lays out: the module
//! path rust-analyzer puts first, the Markdown body and the layout line it
//! puts last.

use vireo_markdown::{Block, Document, Inline, Span};

/// Parsed hover text.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Content {
    /// Where the item lives, such as `core::option::Option<T>`, when the
    /// server sent it as a code block of its own ahead of the signature.
    pub path: Option<String>,
    /// The signature, documentation and anything else, with dividers only
    /// between parts.
    pub blocks: Vec<Block>,
    /// Size and alignment of a type, such as `size = 1, align = 0x1`.
    pub footer: Option<String>,
}

impl Content {
    pub(super) fn parse(text: &str) -> Self {
        // A blank first line keeps a leading divider from reading as front matter.
        let Document { mut blocks } = vireo_markdown::parse(&format!(
            "
{}",
            resolve_references(text)
        ));
        let path = take_path(&mut blocks);
        let footer = take_footer(&mut blocks);
        trim_rules(&mut blocks);
        // A signature stands apart from the prose that follows it.
        if matches!(blocks.first(), Some(Block::Code { .. }))
            && blocks.get(1).is_some_and(|next| !is_rule(next))
        {
            blocks.insert(1, Block::Rule { line: 0 });
        }
        Self {
            path,
            blocks,
            footer,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.path.is_none() && self.blocks.is_empty() && self.footer.is_none()
    }
}

fn is_rule(block: &Block) -> bool {
    matches!(block, Block::Rule { .. })
}

/// Removes and returns a leading code block that only names a module path,
/// when the signature follows in a block of its own.
fn take_path(blocks: &mut Vec<Block>) -> Option<String> {
    let [Block::Code { language, code, .. }, Block::Code { .. }, ..] = blocks.as_slice() else {
        return None;
    };
    if language
        .as_deref()
        .is_some_and(|language| language != "rust")
        || !is_module_path(code)
    {
        return None;
    }
    let path = code.trim().to_owned();
    blocks.remove(0);
    Some(path)
}

/// Whether `code` is one line of `::`-separated names, each of which may
/// carry generic arguments.
fn is_module_path(code: &str) -> bool {
    let code = code.trim();
    if code.is_empty() || code.contains('\n') {
        return false;
    }
    // Generic arguments may hold anything; what is left must be names.
    let mut depth = 0_usize;
    let bare: String = code
        .chars()
        .filter(|c| {
            match c {
                '<' => depth += 1,
                '>' => depth = depth.saturating_sub(1),
                _ => return depth == 0,
            }
            false
        })
        .collect();
    !bare.is_empty()
        && bare
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == ':')
}

/// Removes and returns the last paragraph that reports a type's layout.
fn take_footer(blocks: &mut Vec<Block>) -> Option<String> {
    let at = blocks.iter().rposition(|block| {
        matches!(block, Block::Paragraph { content, .. }
            if content.text.starts_with("size = ") || content.text.starts_with("offset = "))
    })?;
    match blocks.remove(at) {
        Block::Paragraph { content, .. } => Some(content.text),
        _ => None,
    }
}

/// Drops dividers at either end and keeps one where several meet.
fn trim_rules(blocks: &mut Vec<Block>) {
    let mut previous_was_rule = true;
    blocks.retain(|block| {
        let keep = !(is_rule(block) && previous_was_rule);
        previous_was_rule = is_rule(block);
        keep
    });
    while blocks.last().is_some_and(is_rule) {
        blocks.pop();
    }
}

/// A diagnostic message with its backquoted names styled as code. Line
/// breaks stay; other Markdown is not interpreted beyond that.
pub(super) fn message_inline(message: &str) -> Inline {
    let mut out = Inline::default();
    for (index, line) in message.trim().lines().enumerate() {
        if index > 0 {
            out.text.push('\n');
        }
        let base = out.text.len();
        match vireo_markdown::parse(line).blocks.as_slice() {
            [Block::Paragraph { content, .. }] => {
                out.text.push_str(&content.text);
                out.spans.extend(content.spans.iter().map(|span| Span {
                    range: span.range.start + base..span.range.end + base,
                    style: span.style.clone(),
                }));
            }
            _ => out.text.push_str(line),
        }
    }
    out
}

/// Turns the rustdoc references `[`Vec`]` that a server left unresolved into
/// plain inline code, since they have no target to open. Code blocks stay
/// as they are.
fn resolve_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || !line.contains("[`") {
            out.push_str(line);
        } else {
            out.push_str(&resolve_line(line));
        }
    }
    out
}

fn resolve_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find("[`") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let reference = after.find("`]").map(|close| close + 2).filter(|close| {
            // A target or a label for one follows real links.
            *close > 2 && !after[*close..].starts_with(['(', '[', ':'])
        });
        if let Some(close) = reference {
            out.push_str(&after[..close - 1]);
            rest = &after[close..];
        } else {
            out.push('[');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph_text(block: &Block) -> &str {
        match block {
            Block::Paragraph { content, .. } => &content.text,
            other => panic!("not a paragraph: {other:?}"),
        }
    }

    #[test]
    fn rust_analyzer_hover_is_split() {
        let text = "```rust\nsnip::lexer\n```\n\n```rust\nenum Token {\n    Word,\n}\n```\n\n---\n\nA token.\n\n---\n\nsize = 1, align = 0x1, no Drop";
        let content = Content::parse(text);
        assert_eq!(content.path.as_deref(), Some("snip::lexer"));
        assert_eq!(
            content.footer.as_deref(),
            Some("size = 1, align = 0x1, no Drop")
        );
        assert_eq!(content.blocks.len(), 3);
        assert!(matches!(
            &content.blocks[0],
            Block::Code { code, .. } if code == "enum Token {\n    Word,\n}"
        ));
        assert!(is_rule(&content.blocks[1]));
        assert_eq!(paragraph_text(&content.blocks[2]), "A token.");
    }

    #[test]
    fn a_signature_gets_a_divider_before_its_docs() {
        let content = Content::parse("```rust\nfn f()\n```\n\nDocs here.");
        assert!(content.path.is_none());
        assert_eq!(content.blocks.len(), 3);
        assert!(is_rule(&content.blocks[1]));
    }

    #[test]
    fn a_lone_code_block_is_not_a_path() {
        let content = Content::parse("```rust\nstd::vec::Vec\n```");
        assert!(content.path.is_none());
        assert_eq!(content.blocks.len(), 1);
        let content = Content::parse("```rust\nfn f(a: u8)\n```\n\n```rust\nfn g()\n```");
        assert!(content.path.is_none());
    }

    #[test]
    fn module_paths_may_carry_generics() {
        assert!(is_module_path("core::option::Option<T>"));
        assert!(is_module_path("alloc::vec::Vec<(u8, &str)>"));
        assert!(!is_module_path("pub fn f()"));
        assert!(!is_module_path("a\nb"));
        assert!(!is_module_path(""));
    }

    #[test]
    fn dividers_are_trimmed_and_merged() {
        let content = Content::parse("---\n\nOne\n\n---\n\n---\n\nTwo\n\n---\n");
        assert_eq!(content.blocks.len(), 3);
        assert_eq!(paragraph_text(&content.blocks[0]), "One");
        assert!(is_rule(&content.blocks[1]));
        assert_eq!(paragraph_text(&content.blocks[2]), "Two");
    }

    #[test]
    fn field_layout_is_a_footer_too() {
        let content = Content::parse("Docs\n\n---\n\noffset = 0x8, size = 8, align = 8");
        assert_eq!(
            content.footer.as_deref(),
            Some("offset = 0x8, size = 8, align = 8")
        );
        assert_eq!(content.blocks.len(), 1);
    }

    #[test]
    fn unresolved_references_become_code() {
        assert_eq!(
            resolve_references("see [`Vec`] and [`Vec::len`]."),
            "see `Vec` and `Vec::len`."
        );
        assert_eq!(
            resolve_references("[`Vec`](https://x.y) stays"),
            "[`Vec`](https://x.y) stays"
        );
        assert_eq!(resolve_references("[`a`][b] stays"), "[`a`][b] stays");
        assert_eq!(
            resolve_references("```\n[`x`]\n```\n[`y`]"),
            "```\n[`x`]\n```\n`y`"
        );
        assert_eq!(resolve_references("an [array[0]] ["), "an [array[0]] [");
    }

    #[test]
    fn messages_style_their_code_and_keep_lines() {
        let inline = message_inline(
            "expected `u32`, found `&str`
note: see `x`",
        );
        assert_eq!(
            inline.text,
            "expected u32, found &str
note: see x"
        );
        assert_eq!(inline.spans.len(), 3);
        assert!(inline.spans.iter().all(|span| span.style.code));
        assert_eq!(&inline.text[inline.spans[2].range.clone()], "x");
        assert_eq!(message_inline("a # b").text, "a # b");
    }

    #[test]
    fn empty_text_has_no_content() {
        assert!(Content::parse("  \n").is_empty());
    }
}
