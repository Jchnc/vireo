use std::time::{Duration, Instant};

use super::*;

fn walk_inlines(blocks: &[Block], visit: &mut impl FnMut(&Inline)) {
    for block in blocks {
        match block {
            Block::Heading { content, .. } | Block::Paragraph { content, .. } => visit(content),
            Block::Quote { blocks, .. } => walk_inlines(blocks, visit),
            Block::List { items, .. } => {
                for item in items {
                    walk_inlines(&item.blocks, visit);
                }
            }
            Block::Table { header, rows, .. } => {
                header
                    .iter()
                    .chain(rows.iter().flatten())
                    .for_each(&mut *visit);
            }
            Block::Code { .. } | Block::Rule { .. } | Block::Html { .. } | Block::Image { .. } => {}
        }
    }
}

fn assert_spans_valid(inline: &Inline) {
    let mut previous: Option<&Span> = None;
    for span in &inline.spans {
        let Range { start, end } = span.range;
        assert!(start < end, "empty span in {inline:?}");
        assert!(end <= inline.text.len(), "span past the text in {inline:?}");
        assert!(
            inline.text.is_char_boundary(start) && inline.text.is_char_boundary(end),
            "span splits a character in {inline:?}"
        );
        assert_ne!(span.style, Style::default(), "unstyled span in {inline:?}");
        if let Some(previous) = previous {
            assert!(
                previous.range.end <= start,
                "overlapping or unsorted in {inline:?}"
            );
            assert!(
                previous.range.end < start || previous.style != span.style,
                "unmerged neighbours in {inline:?}"
            );
        }
        previous = Some(span);
    }
}

fn assert_document_valid(document: &Document) {
    walk_inlines(&document.blocks, &mut assert_spans_valid);
    let lines: Vec<usize> = document.blocks.iter().map(Block::line).collect();
    assert!(lines.is_sorted(), "top-level lines out of order: {lines:?}");
}

/// Parses and checks the invariants every document must satisfy.
fn doc(source: &str) -> Document {
    let document = parse(source);
    assert_document_valid(&document);
    document
}

fn inline_of(block: &Block) -> &Inline {
    match block {
        Block::Heading { content, .. } | Block::Paragraph { content, .. } => content,
        other => panic!("not an inline block: {other:?}"),
    }
}

/// The styled pieces of an inline, for readable assertions.
fn pieces(inline: &Inline) -> Vec<(&str, &Style)> {
    inline
        .spans
        .iter()
        .map(|s| (&inline.text[s.range.clone()], &s.style))
        .collect()
}

fn bold() -> Style {
    Style {
        bold: true,
        ..Style::default()
    }
}

fn italic() -> Style {
    Style {
        italic: true,
        ..Style::default()
    }
}

fn link(url: &str) -> Style {
    Style {
        link: Some(url.to_owned()),
        ..Style::default()
    }
}

#[test]
fn headings_have_levels_and_lines() {
    let document = doc("# One\n\n## Two\n\n###### Six\n\nSetext\n=====\n");
    let levels: Vec<(u8, &str, usize)> = document
        .blocks
        .iter()
        .map(|b| match b {
            Block::Heading {
                level,
                content,
                line,
            } => (*level, content.text.as_str(), *line),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        levels,
        [
            (1, "One", 0),
            (2, "Two", 2),
            (6, "Six", 4),
            (1, "Setext", 6)
        ]
    );
}

#[test]
fn inline_styles_nest_and_combine() {
    let document = doc("plain **bold *both* bold** `code` ~~gone~~ [site](https://a.b)");
    let inline = inline_of(&document.blocks[0]);
    assert_eq!(inline.text, "plain bold both bold code gone site");
    let both = Style {
        bold: true,
        italic: true,
        ..Style::default()
    };
    let code = Style {
        code: true,
        ..Style::default()
    };
    let strike = Style {
        strikethrough: true,
        ..Style::default()
    };
    assert_eq!(
        pieces(inline),
        [
            ("bold ", &bold()),
            ("both", &both),
            (" bold", &bold()),
            ("code", &code),
            ("gone", &strike),
            ("site", &link("https://a.b")),
        ]
    );
}

#[test]
fn adjacent_equal_styles_merge() {
    let document = doc("**a** **b**\n\n*x**y**z*");
    let first = inline_of(&document.blocks[0]);
    // The space between is unstyled, so the two bold runs stay apart.
    assert_eq!(pieces(first), [("a", &bold()), ("b", &bold())]);
    let second = inline_of(&document.blocks[1]);
    let both = Style {
        bold: true,
        italic: true,
        ..Style::default()
    };
    assert_eq!(
        pieces(second),
        [("x", &italic()), ("y", &both), ("z", &italic())]
    );
}

#[test]
fn code_in_emphasis_and_links_keep_all_flags() {
    let document = doc("[**`x`**](u)");
    let inline = inline_of(&document.blocks[0]);
    let style = Style {
        bold: true,
        code: true,
        link: Some("u".into()),
        ..Style::default()
    };
    assert_eq!(pieces(inline), [("x", &style)]);
}

#[test]
fn autolinks_become_links() {
    let document = doc("see <https://example.com/a> and https://b.org/x and www.c.dev too");
    let inline = inline_of(&document.blocks[0]);
    assert_eq!(
        inline.text,
        "see https://example.com/a and https://b.org/x and www.c.dev too"
    );
    let urls: Vec<&str> = inline
        .spans
        .iter()
        .filter_map(|s| s.style.link.as_deref())
        .collect();
    assert_eq!(
        urls,
        [
            "https://example.com/a",
            "https://b.org/x",
            "http://www.c.dev"
        ]
    );
}

#[test]
fn soft_and_hard_breaks() {
    let document = doc("one\ntwo  \nthree\\\nfour");
    assert_eq!(inline_of(&document.blocks[0]).text, "one two\nthree\nfour");
}

#[test]
fn inline_html_and_entities() {
    let document = doc("a <b>bold</b> &amp; &copy; done");
    assert_eq!(
        inline_of(&document.blocks[0]).text,
        "a <b>bold</b> & © done"
    );
}

#[test]
fn nested_lists_keep_their_blocks() {
    let document = doc("- one\n  - inner\n  - inner two\n- two\n\n  continued\n");
    let Block::List {
        start: None,
        items,
        line: 0,
    } = &document.blocks[0]
    else {
        panic!("{:?}", document.blocks);
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].line, 0);
    assert_eq!(inline_of(&items[0].blocks[0]).text, "one");
    let Block::List {
        items: inner,
        line: 1,
        ..
    } = &items[0].blocks[1]
    else {
        panic!("{:?}", items[0].blocks);
    };
    assert_eq!(inner.len(), 2);
    assert_eq!(inner[1].line, 2);
    assert_eq!(items[1].line, 3);
    assert_eq!(items[1].blocks.len(), 2);
    assert_eq!(inline_of(&items[1].blocks[1]).text, "continued");
}

#[test]
fn ordered_lists_keep_their_start() {
    let document = doc("3. three\n4. four\n\ntext\n\n1) one\n");
    let starts: Vec<Option<u64>> = document
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::List { start, .. } => Some(*start),
            _ => None,
        })
        .collect();
    assert_eq!(starts, [Some(3), Some(1)]);
}

#[test]
fn task_items_carry_their_state() {
    let document = doc("- [x] done\n- [ ] todo\n- plain\n");
    let Block::List { items, .. } = &document.blocks[0] else {
        panic!()
    };
    let tasks: Vec<Option<bool>> = items.iter().map(|i| i.task).collect();
    assert_eq!(tasks, [Some(true), Some(false), None]);
    assert_eq!(inline_of(&items[0].blocks[0]).text, "done");
}

#[test]
fn quotes_nest() {
    let document = doc("> outer\n>\n> > inner\n");
    let Block::Quote {
        alert: None,
        blocks,
        line: 0,
    } = &document.blocks[0]
    else {
        panic!("{:?}", document.blocks);
    };
    assert_eq!(inline_of(&blocks[0]).text, "outer");
    assert!(matches!(
        &blocks[1],
        Block::Quote {
            alert: None,
            line: 2,
            ..
        }
    ));
}

#[test]
fn alerts_are_quotes_with_a_kind() {
    for (marker, kind) in [
        ("NOTE", "note"),
        ("TIP", "tip"),
        ("IMPORTANT", "important"),
        ("WARNING", "warning"),
        ("CAUTION", "caution"),
    ] {
        let document = doc(&format!("para\n\n> [!{marker}]\n> body text\n"));
        let Block::Quote {
            alert,
            blocks,
            line: 2,
        } = &document.blocks[1]
        else {
            panic!("{:?}", document.blocks);
        };
        assert_eq!(alert.as_deref(), Some(kind));
        assert_eq!(inline_of(&blocks[0]).text, "body text");
    }
}

#[test]
fn unknown_alert_marker_stays_a_plain_quote() {
    let document = doc("> [!BOGUS]\n> text\n");
    assert!(matches!(
        &document.blocks[0],
        Block::Quote { alert: None, .. }
    ));
}

#[test]
fn code_fences_report_language_without_trailing_newline() {
    let document = doc(
        "```rust ignore\nfn main() {}\n\n```\n\n```{.python .numberLines}\nx = 1\n```\n\n```\nbare\n```\n",
    );
    let found: Vec<(Option<&str>, &str)> = document
        .blocks
        .iter()
        .map(|b| match b {
            Block::Code { language, code, .. } => (language.as_deref(), code.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        found,
        [
            (Some("rust"), "fn main() {}\n"),
            (Some("python"), "x = 1"),
            (None, "bare")
        ]
    );
}

#[test]
fn indented_code_has_no_language() {
    let document = doc("text\n\n    indented\n    more\n");
    assert_eq!(
        document.blocks[1],
        Block::Code {
            language: None,
            code: "indented\nmore".into(),
            line: 2
        }
    );
}

#[test]
fn tables_keep_alignment_and_cells() {
    let document =
        doc("| a | *b* | c | d |\n|:--|:-:|--:|---|\n| 1 | **2** | 3 | 4 |\n| 5 | 6 | 7 | 8 |\n");
    let Block::Table {
        alignments,
        header,
        rows,
        line: 0,
    } = &document.blocks[0]
    else {
        panic!("{:?}", document.blocks);
    };
    assert_eq!(
        alignments,
        &[Align::Left, Align::Center, Align::Right, Align::None]
    );
    let header_text: Vec<&str> = header.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(header_text, ["a", "b", "c", "d"]);
    assert_eq!(header[1].spans[0].style, italic());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][1].spans[0].style, bold());
    assert_eq!(rows[1][3].text, "8");
}

#[test]
fn rules_and_html_blocks() {
    let document = doc("above\n\n---\n\n<div>\n  raw\n</div>\n\n***\n");
    assert_eq!(document.blocks[1], Block::Rule { line: 2 });
    assert_eq!(
        document.blocks[2],
        Block::Html {
            html: "<div>\n  raw\n</div>".into(),
            line: 4
        }
    );
    assert_eq!(document.blocks[3], Block::Rule { line: 8 });
}

#[test]
fn a_lone_image_is_a_block() {
    let document = doc("![A *logo*](logo.png \"title\")\n");
    assert_eq!(
        document.blocks,
        [Block::Image {
            url: "logo.png".into(),
            alt: "A logo".into(),
            line: 0
        }]
    );
}

#[test]
fn an_image_among_text_is_a_link() {
    let document = doc("see ![the logo](logo.png) here and ![](bare.png)");
    let inline = inline_of(&document.blocks[0]);
    assert_eq!(inline.text, "see the logo here and bare.png");
    assert_eq!(
        pieces(inline),
        [
            ("the logo", &link("logo.png")),
            ("bare.png", &link("bare.png"))
        ]
    );
}

#[test]
fn a_linked_badge_points_at_the_link() {
    let document = doc("[![build](badge.svg)](https://ci.example)\n");
    let inline = inline_of(&document.blocks[0]);
    assert_eq!(pieces(inline), [("build", &link("https://ci.example"))]);
}

#[test]
fn two_images_stay_inline() {
    let document = doc("![a](1.png) ![b](2.png)\n");
    assert_eq!(inline_of(&document.blocks[0]).text, "a b");
}

#[test]
fn yaml_front_matter_is_skipped() {
    let document = doc("---\ntitle: x\ntags: [a]\n---\n# Real\n");
    assert_eq!(document.blocks.len(), 1);
    assert!(matches!(
        &document.blocks[0],
        Block::Heading { line: 4, .. }
    ));
}

#[test]
fn toml_front_matter_is_skipped() {
    let document = doc("+++\ntitle = \"x\"\n+++\r\n# Real\n\ntext\n");
    assert_eq!(document.blocks.len(), 2);
    assert!(matches!(
        &document.blocks[0],
        Block::Heading { line: 3, .. }
    ));
    assert!(matches!(
        &document.blocks[1],
        Block::Paragraph { line: 5, .. }
    ));
}

#[test]
fn unclosed_or_late_front_matter_is_content() {
    let unclosed = doc("+++\n# Title\n");
    assert!(unclosed.plain_text().contains("Title"));
    let late = doc("text\n\n+++\na\n+++\n");
    assert!(late.plain_text().contains('a'));
}

#[test]
fn a_rule_at_the_start_is_not_front_matter_without_a_closer() {
    let document = doc("---\n\ntext\n");
    assert!(matches!(&document.blocks[0], Block::Rule { line: 0 }));
}

#[test]
fn footnotes_are_numbered_and_listed_last() {
    let document = doc("A[^b] and B[^a] and again[^b].\n\n[^a]: Second.\n[^b]: First.\n\nTail.\n");
    assert_eq!(
        inline_of(&document.blocks[0]).text,
        "A[1] and B[2] and again[1]."
    );
    assert_eq!(inline_of(&document.blocks[1]).text, "Tail.");
    assert!(matches!(&document.blocks[2], Block::Rule { .. }));
    let Block::List {
        start: Some(1),
        items,
        ..
    } = &document.blocks[3]
    else {
        panic!("{:?}", document.blocks);
    };
    let notes: Vec<&str> = items
        .iter()
        .map(|i| inline_of(&i.blocks[0]).text.as_str())
        .collect();
    assert_eq!(notes, ["First.", "Second."]);
}

#[test]
fn undefined_footnote_references_stay_text() {
    let document = doc("lost[^x] note\n");
    assert_eq!(document.blocks.len(), 1);
    assert_eq!(inline_of(&document.blocks[0]).text, "lost[^x] note");
}

#[test]
fn lines_follow_the_source() {
    let document = doc(
        "# H\n\npara one\nstill one\n\n- a\n- b\n\n> q\n\n```\ncode\n```\n\n| a |\n|---|\n| b |\n",
    );
    let lines: Vec<usize> = document.blocks.iter().map(Block::line).collect();
    assert_eq!(lines, [0, 2, 5, 8, 10, 14]);
}

#[test]
fn block_index_at_line_picks_the_last_block_started() {
    let document = doc("# H\n\npara one\nstill one\n\n- a\n- b\n\n> q\n");
    assert_eq!(document.block_index_at_line(0), Some(0));
    assert_eq!(document.block_index_at_line(1), Some(0));
    assert_eq!(document.block_index_at_line(2), Some(1));
    assert_eq!(document.block_index_at_line(3), Some(1));
    assert_eq!(document.block_index_at_line(5), Some(2));
    assert_eq!(document.block_index_at_line(6), Some(2));
    assert_eq!(document.block_index_at_line(8), Some(3));
    assert_eq!(document.block_index_at_line(1_000), Some(3));
}

#[test]
fn block_index_at_line_before_any_block() {
    assert_eq!(parse("").block_index_at_line(0), None);
    let document = doc("---\nk: v\n---\n# H\n");
    assert_eq!(document.block_index_at_line(1), None);
    assert_eq!(document.block_index_at_line(3), Some(0));
}

#[test]
fn crlf_input_matches_lf_input() {
    let source = "# Title\n\nsome *text*\nover two lines\n\n- a\n- b\n\n```rs\ncode\nmore\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    let crlf = source.replace('\n', "\r\n");
    assert_eq!(doc(&crlf), doc(source));
}

#[test]
fn unicode_ranges_stay_on_char_boundaries() {
    let document = doc("héllo **wörld 🎉 日本語** and `ünï` ~~ça~~ 👨‍👩‍👧 [🔗](https://x.y/é)");
    let inline = inline_of(&document.blocks[0]);
    assert_eq!(
        pieces(inline),
        [
            ("wörld 🎉 日本語", &bold()),
            (
                "ünï",
                &Style {
                    code: true,
                    ..Style::default()
                }
            ),
            (
                "ça",
                &Style {
                    strikethrough: true,
                    ..Style::default()
                }
            ),
            ("🔗", &link("https://x.y/é")),
        ]
    );
    let first = &inline.spans[0];
    assert_eq!(first.range, "héllo ".len().."héllo wörld 🎉 日本語".len());
}

#[test]
fn plain_text_joins_blocks() {
    let document = doc(
        "# Title\n\nSome *text*.\n\n- a\n- b\n\n---\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\n```\ncode\n```\n",
    );
    assert_eq!(
        document.plain_text(),
        "Title\nSome text.\na\nb\nx\ty\n1\t2\ncode"
    );
    assert_eq!(parse("").plain_text(), "");
}

#[test]
fn empty_and_blank_input_have_no_blocks() {
    assert_eq!(parse(""), Document::default());
    assert_eq!(parse("\n\n   \n"), Document::default());
}

/// Small deterministic generator so failures reproduce without a dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % bound as u64).expect("fits in usize")
    }
}

#[test]
fn random_bytes_never_panic() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..500 {
        let len = rng.below(400);
        let bytes: Vec<u8> = (0..len).map(|_| rng.next().to_le_bytes()[0]).collect();
        doc(&String::from_utf8_lossy(&bytes));
    }
}

#[test]
fn random_markup_never_panics() {
    const TOKENS: &[&str] = &[
        "*",
        "**",
        "_",
        "~~",
        "`",
        "```",
        "[",
        "]",
        "(",
        ")",
        "![",
        "](",
        "<",
        ">",
        "> ",
        "- ",
        "1. ",
        "[ ] ",
        "[x] ",
        "#",
        "## ",
        "|",
        "|--|",
        ":-:",
        "---",
        "+++",
        "***",
        "\n",
        "\n\n",
        "\r\n",
        "  ",
        "\t",
        "[^1]",
        "[^1]: ",
        "> [!NOTE]\n",
        "<div>",
        "</div>",
        "&amp;",
        "\\",
        "http://a.b",
        "é",
        "🎉",
        "\u{0}",
        "=",
    ];
    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    for _ in 0..1_500 {
        let source: String = (0..rng.below(120))
            .map(|_| TOKENS[rng.below(TOKENS.len())])
            .collect();
        doc(&source);
    }
}

#[test]
fn hostile_inputs_never_panic() {
    let inputs = [
        "> ".repeat(50_000),
        "- ".repeat(20_000),
        "1. ".repeat(20_000),
        "[".repeat(50_000),
        "![".repeat(20_000),
        "*a ".repeat(20_000),
        "`".repeat(50_000),
        "<".repeat(50_000),
        "|a".repeat(10_000) + "\n" + &"|-".repeat(10_000) + "\n",
        "[^a]".repeat(10_000) + "\n\n[^a]: x\n",
        "\n".repeat(100_000),
        "\u{0}\u{0}\u{feff}\r\r\n\n\u{2028}".to_owned(),
        "---\n".to_owned(),
        "+++\n+++\n".to_owned(),
    ];
    for input in &inputs {
        doc(input);
    }
}

#[test]
fn a_megabyte_readme_parses_quickly() {
    let section = "## Section\n\nSome **bold** and *italic* text with `code` and a [link](https://example.com/x), plus 日本語 text.\n\n- item one\n- [x] item two\n  - nested\n\n> [!NOTE]\n> careful\n\n```rust\nfn main() {}\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n";
    let source = section.repeat(1_000_000 / section.len() + 1);
    assert!(source.len() >= 1_000_000);
    let start = Instant::now();
    let document = parse(&source);
    let elapsed = start.elapsed();
    assert!(document.blocks.len() > 1_000);
    // Debug builds are an order of magnitude slower; the bound only catches
    // quadratic behaviour there.
    let limit = if cfg!(debug_assertions) {
        Duration::from_secs(5)
    } else {
        Duration::from_millis(100)
    };
    assert!(elapsed < limit, "took {elapsed:?}");
}
