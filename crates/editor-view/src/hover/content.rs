//! Hover text taken apart into the pieces the popup lays out: the module
//! path rust-analyzer puts first, the Markdown body and the layout line it
//! puts last.

use vireo_markdown::{Block, Document, Inline, Span};

/// Parsed hover text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Content {
    /// Where the item lives, such as `core::option::Option<T>`, when the
    /// server sent it as a code block of its own ahead of the signature.
    pub path: Option<String>,
    /// The signature, documentation and anything else, with dividers only
    /// between parts.
    pub blocks: Vec<Block>,
    /// Size and alignment of a type, such as `size = 1, align = 0x1`.
    pub footer: Option<String>,
}

/// Turns the name in a reference such as ``[`Foo`]`` into a link target.
pub(super) type Resolve<'a> = &'a dyn Fn(&str) -> Option<String>;

impl Content {
    /// Content for `text`, with references that name nothing left as code.
    pub(crate) fn parse(text: &str) -> Self {
        Self::parse_with(text, &|_| None)
    }

    /// Content for `text`; `resolve` finds targets for the references the
    /// server left unresolved.
    pub(super) fn parse_with(text: &str, resolve: Resolve<'_>) -> Self {
        // A blank first line keeps a leading divider from reading as front matter.
        let Document { mut blocks } = vireo_markdown::parse(&format!(
            "
{}",
            resolve_references(&structure_tags(text), resolve)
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

    /// Whether more than a signature is said: prose, a list, an example.
    pub(crate) fn has_docs(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| !matches!(block, Block::Code { .. } | Block::Rule { .. }))
    }

    /// Adds `docs` after what is said, under a divider.
    pub(super) fn append(&mut self, docs: Self) {
        if !self.blocks.is_empty() && !docs.blocks.is_empty() {
            self.blocks.push(Block::Rule { line: 0 });
        }
        self.blocks.extend(docs.blocks);
        trim_rules(&mut self.blocks);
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

/// The tag a documentation line starts with, and what follows it: `*@param* `a` — one`, the way
/// servers and the source's own comments write it, or a bare `@param a - one`.
fn tag_of(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let (tag, rest) = if let Some(starred) = line.strip_prefix("*@") {
        starred.split_once('*')?
    } else {
        let bare = line.strip_prefix('@')?;
        bare.split_once(char::is_whitespace).unwrap_or((bare, ""))
    };
    (!tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphabetic())).then_some((tag, rest))
}

/// What a tag's description says, without the dash that joins it to the name before.
fn described(rest: &str) -> &str {
    let rest = rest.trim();
    ["\u{2014}", "\u{2013}", "-"]
        .iter()
        .find_map(|dash| rest.strip_prefix(dash))
        .unwrap_or(rest)
        .trim()
}

/// A parameter or exception as a list item: `a — what it is`, with the name as code.
fn named_item(rest: &str) -> String {
    let rest = rest.trim();
    if rest.starts_with('`') || rest.is_empty() {
        return format!("- {rest}");
    }
    let (name, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let tail = described(tail);
    if tail.is_empty() {
        format!("- `{name}`")
    } else {
        format!("- `{name}` \u{2014} {tail}")
    }
}

/// Sets out the tags of a doc comment, which a server writes as lines of
/// text: the parameters as a list under their own heading, what is returned
/// and thrown, examples and what is deprecated, each where it can be found
/// at a glance. Code blocks are left as they are.
fn structure_tags(text: &str) -> String {
    #[derive(PartialEq, Clone, Copy)]
    enum Section {
        Params,
        Returns,
        Throws,
        Example,
        See,
    }

    let mut out: Vec<String> = Vec::new();
    let mut fenced = false;
    let mut section: Option<Section> = None;
    let mut found = false;
    let apart = |out: &mut Vec<String>| {
        if out.last().is_some_and(|last| !last.is_empty()) {
            out.push(String::new());
        }
    };
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            out.push(line.to_owned());
            continue;
        }
        let tag = if fenced { None } else { tag_of(line) };
        let Some((tag, rest)) = tag else {
            if !fenced && !line.trim().is_empty() {
                section = None;
            }
            out.push(line.to_owned());
            continue;
        };
        let wanted = match tag {
            "param" | "arg" | "argument" => Some(Section::Params),
            "returns" | "return" => Some(Section::Returns),
            "throws" | "exception" => Some(Section::Throws),
            "example" => Some(Section::Example),
            "see" => Some(Section::See),
            "deprecated" => None,
            _ => {
                out.push(line.to_owned());
                continue;
            }
        };
        found = true;
        let Some(wanted) = wanted else {
            apart(&mut out);
            out.push("> [!WARNING]".to_owned());
            let reason = described(rest);
            out.push(if reason.is_empty() {
                "> Deprecated".to_owned()
            } else {
                format!("> Deprecated \u{2014} {reason}")
            });
            out.push(String::new());
            section = None;
            continue;
        };
        if section != Some(wanted) {
            apart(&mut out);
            out.push(
                match wanted {
                    Section::Params => "##### Parameters",
                    Section::Returns => "##### Returns",
                    Section::Throws => "##### Throws",
                    Section::Example => "##### Example",
                    Section::See => "##### See also",
                }
                .to_owned(),
            );
            out.push(String::new());
            section = Some(wanted);
        }
        match wanted {
            Section::Params | Section::Throws => out.push(named_item(rest)),
            Section::See => out.push(format!("- {}", rest.trim())),
            Section::Returns | Section::Example => {
                let said = described(rest);
                if !said.is_empty() {
                    out.push(said.to_owned());
                    out.push(String::new());
                }
            }
        }
    }
    if !found {
        return text.to_owned();
    }
    out.join("\n")
}

/// Turns the rustdoc references `[`Vec`]` that a server left unresolved into
/// links when `resolve` knows where they go and into plain inline code when
/// it does not. Code blocks stay as they are.
fn resolve_references(text: &str, resolve: Resolve<'_>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced || !line.contains("[`") {
            out.push_str(line);
        } else {
            out.push_str(&resolve_line(line, resolve));
        }
    }
    out
}

fn resolve_line(line: &str, resolve: Resolve<'_>) -> String {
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
            let code = &after[..close - 1];
            let target = resolve(code.trim_matches('`'));
            match target {
                Some(target) => {
                    out.push('[');
                    out.push_str(code);
                    out.push_str("](");
                    out.push_str(&target);
                    out.push(')');
                }
                None => out.push_str(code),
            }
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
            resolve_references("see [`Vec`] and [`Vec::len`].", &|_| None),
            "see `Vec` and `Vec::len`."
        );
        assert_eq!(
            resolve_references("[`Vec`](https://x.y) stays", &|_| None),
            "[`Vec`](https://x.y) stays"
        );
        assert_eq!(
            resolve_references("[`a`][b] stays", &|_| None),
            "[`a`][b] stays"
        );
        assert_eq!(
            resolve_references("```\n[`x`]\n```\n[`y`]", &|_| None),
            "```\n[`x`]\n```\n`y`"
        );
        // A reference the file can resolve becomes a link.
        let resolve = |name: &str| (name == "Vec").then(|| "symbol:12".to_owned());
        assert_eq!(
            resolve_references("see [`Vec`] and [`Map`].", &resolve),
            "see [`Vec`](symbol:12) and `Map`."
        );
        assert_eq!(
            resolve_references("an [array[0]] [", &|_| None),
            "an [array[0]] ["
        );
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

    // The Markdown real servers send for a documented function, as
    // `vireo_lsp::hover_markdown` hands it over.
    const TSSERVER: &str = "```typescript\nconst loggedUrl: (url: string) => string\n```\n\nA request's address as logs show it.\n\n*@param* `url` \u{2014} the address as received\n\n*@returns* \u{2014} the address that is safe to log";
    const TSSERVER_DIVIDED: &str = "```typescript\nfunction add(a: number, b: number): number\n```\n---\nAdds two numbers.\n\n@param a \u{2014} the first";
    const PYRIGHT: &str = "```python\n(function) def add(a: int, b: int) -> int\n```\n---\nAdds two numbers.\n\n#### Parameters\n\n- `a`: the first";
    const GOPLS: &str = "```go\nfunc Add(a int, b int) int\n```\n\n---\n\nAdd returns the sum.\n\n\n[`p.Add` on pkg.go.dev](https://pkg.go.dev/example.com/p#Add)";
    const RUST_ANALYZER: &str = "```rust\nsnip::lexer\n```\n\n```rust\npub fn add(a: u32, b: u32) -> u32\n```\n\n---\n\nAdds two numbers.\n\n# Examples\n\n```rust\nassert_eq!(add(1, 2), 3);\n```\n\n---\n\nsize = 0, align = 0x1";

    #[test]
    fn typescript_hover_keeps_the_jsdoc_and_its_tags() {
        let content = Content::parse(TSSERVER);
        assert!(content.has_docs());
        assert!(
            matches!(&content.blocks[0], Block::Code { language, .. } if language.as_deref() == Some("typescript"))
        );
        assert!(is_rule(&content.blocks[1]));
        assert_eq!(
            paragraph_text(&content.blocks[2]),
            "A request's address as logs show it."
        );
        // The parameters are a list under their heading; what is returned follows under its own.
        assert_eq!(headings(&content), ["Parameters", "Returns"]);
        let items = list_items(&content);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0], "url \u{2014} the address as received");
        assert_eq!(
            paragraph_text(content.blocks.last().expect("a block")),
            "the address that is safe to log"
        );
    }

    fn headings(content: &Content) -> Vec<&str> {
        content
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Heading { content, .. } => Some(content.text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The text of every item of the lists, first paragraphs only.
    fn list_items(content: &Content) -> Vec<String> {
        content
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::List { items, .. } => Some(items),
                _ => None,
            })
            .flatten()
            .filter_map(|item| match item.blocks.first() {
                Some(Block::Paragraph { content, .. }) => Some(content.text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn pyright_docstring_indents_are_spaces_not_entities() {
        // As pyright writes a docstring with an `Args:` section.
        let text = "```python\n(function) def add(\n    a: int,\n    b: int\n) -> int\n```\n---\nAdds two numbers.\nArgs:  \n&nbsp;&nbsp;&nbsp;&nbsp;a: the first  \n&nbsp;&nbsp;&nbsp;&nbsp;b: the second";
        let content = Content::parse(text);
        let Some(Block::Paragraph { content, .. }) = content.blocks.last() else {
            panic!("a paragraph of docs");
        };
        assert!(!content.text.contains("&nbsp;"), "{:?}", content.text);
        assert!(content.text.contains("a: the first"), "{:?}", content.text);
    }

    #[test]
    fn jsdoc_tags_are_set_out_as_sections() {
        // As typescript-language-server writes a function's tags.
        let text = "```typescript\nfunction add(a: number, b: number): number\n```\nAdds two numbers.\n\n*@param* `a` \u{2014} the first  \n*@param* `b` \u{2014} the second  \n*@returns* \u{2014} their sum  \n*@example*  \n```typescript\nadd(1, 2);\n```";
        let content = Content::parse(text);
        assert_eq!(headings(&content), ["Parameters", "Returns", "Example"]);
        assert_eq!(
            list_items(&content),
            ["a \u{2014} the first", "b \u{2014} the second"]
        );
        // The example keeps its code, which is not taken for tags.
        assert!(
            content
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Code { code, .. } if code == "add(1, 2);"))
        );
    }

    #[test]
    fn bare_tags_and_deprecations_are_set_out_too() {
        let content = Content::parse(
            "Old.\n\n@param a - the first\n@throws RangeError when empty\n@deprecated use plus\n@see plus",
        );
        assert_eq!(headings(&content), ["Parameters", "Throws", "See also"]);
        assert_eq!(
            list_items(&content),
            [
                "a \u{2014} the first".to_owned(),
                "RangeError \u{2014} when empty".to_owned(),
                "plus".to_owned()
            ]
        );
        assert!(content.blocks.iter().any(|block| matches!(
            block,
            Block::Quote { alert: Some(kind), .. } if kind == "warning"
        )));
    }

    #[test]
    fn text_that_only_looks_like_a_tag_stays_as_it_is() {
        for text in [
            "Install @types/node first.",
            "@babel/core is needed.",
            "an @unknown tag",
        ] {
            assert_eq!(structure_tags(text), text);
        }
        // Inside code nothing is a tag.
        let code = "```ts\n@param x\n```";
        assert_eq!(structure_tags(code), code);
    }

    #[test]
    fn a_divider_straight_after_the_signature_is_kept() {
        for text in [TSSERVER_DIVIDED, PYRIGHT] {
            let content = Content::parse(text);
            assert!(content.has_docs(), "{text}");
            assert!(is_rule(&content.blocks[1]), "{:?}", content.blocks);
            assert_eq!(paragraph_text(&content.blocks[2]), "Adds two numbers.");
        }
    }

    #[test]
    fn gopls_hover_keeps_the_text_and_the_link() {
        let content = Content::parse(GOPLS);
        assert!(content.has_docs());
        assert_eq!(paragraph_text(&content.blocks[2]), "Add returns the sum.");
        assert!(matches!(
            content.blocks.last(),
            Some(Block::Paragraph { content, .. })
                if content.spans.iter().any(|span| span.style.link.is_some())
        ));
    }

    #[test]
    fn rust_analyzer_hover_with_examples_keeps_everything() {
        let content = Content::parse(RUST_ANALYZER);
        assert_eq!(content.path.as_deref(), Some("snip::lexer"));
        assert!(content.has_docs());
        assert!(content.blocks.iter().any(
            |block| matches!(block, Block::Code { code, .. } if code.starts_with("assert_eq!"))
        ));
    }

    #[test]
    fn a_signature_alone_has_no_docs() {
        assert!(!Content::parse("```typescript\nconst x: number\n```").has_docs());
        assert!(!Content::parse("```rust\nsnip::lexer\n```\n\n```rust\nfn f()\n```").has_docs());
        assert!(!Content::parse("").has_docs());
    }

    #[test]
    fn docs_from_the_source_go_under_a_signature_without_any() {
        let mut content = Content::parse("```typescript\nconst x: number\n```");
        content.append(Content::parse("A number.\n\n*@param* `a` \u{2014} one"));
        assert_eq!(content.blocks.len(), 5);
        assert!(is_rule(&content.blocks[1]));
        assert_eq!(paragraph_text(&content.blocks[2]), "A number.");
        assert!(content.has_docs());
        // With nothing before them they stand alone.
        let mut empty = Content::default();
        empty.append(Content::parse("Docs."));
        assert_eq!(empty.blocks.len(), 1);
    }

    #[test]
    fn references_the_file_resolves_become_links() {
        let resolve = |name: &str| (name == "Foo").then(|| "symbol:7".to_owned());
        let content = Content::parse_with("See [`Foo`] and [`Bar`].", &resolve);
        let Block::Paragraph { content, .. } = &content.blocks[0] else {
            panic!("a paragraph");
        };
        assert_eq!(content.text, "See Foo and Bar.");
        let links: Vec<_> = content
            .spans
            .iter()
            .filter_map(|span| span.style.link.as_deref())
            .collect();
        assert_eq!(links, ["symbol:7"]);
    }
}
