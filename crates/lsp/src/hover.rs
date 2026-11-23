//! Hover contents as Markdown, whichever of the three shapes a server answers with.

use lsp_types::{HoverContents, MarkedString, MarkupContent, MarkupKind};

/// The Markdown a server's hover says: a markup string as it is, plain text
/// with its Markdown characters escaped, and the older marked strings, in
/// which `{language, value}` pairs become code blocks that a divider sets
/// apart from the prose after them.
#[must_use]
pub fn hover_markdown(contents: HoverContents) -> String {
    match contents {
        HoverContents::Markup(markup) => markup_markdown(markup),
        HoverContents::Scalar(part) => marked_markdown(part),
        HoverContents::Array(parts) => {
            let mut out = String::new();
            let mut after_code = false;
            for part in parts {
                let is_code = matches!(part, MarkedString::LanguageString(_));
                let text = marked_markdown(part);
                if text.trim().is_empty() {
                    continue;
                }
                if !out.is_empty() {
                    out.push_str(if after_code { "\n\n---\n\n" } else { "\n\n" });
                }
                out.push_str(&text);
                after_code = is_code;
            }
            out
        }
    }
}

fn markup_markdown(markup: MarkupContent) -> String {
    match markup.kind {
        MarkupKind::Markdown => markup.value,
        MarkupKind::PlainText => escape(&markup.value),
    }
}

fn marked_markdown(part: MarkedString) -> String {
    match part {
        MarkedString::String(text) => text,
        MarkedString::LanguageString(code) => fence(&code.language, &code.value),
    }
}

/// `code` as a fenced block that its own backquotes cannot end early.
fn fence(language: &str, code: &str) -> String {
    let longest = code
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let ticks = "`".repeat((longest + 1).max(3));
    format!("{ticks}{language}\n{}\n{ticks}", code.trim_end())
}

/// Plain text that reads as itself in Markdown, with its line breaks kept.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut after_blank = false;
    for (index, line) in text.trim().lines().enumerate() {
        let blank = line.trim().is_empty();
        if index > 0 {
            // Blank lines separate paragraphs; any other break stays one.
            out.push_str(if blank || after_blank { "\n" } else { "\\\n" });
        }
        after_blank = blank;
        for c in line.chars() {
            if "\\`*_[]<>#|~".contains(c) {
                out.push('\\');
            }
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use lsp_types::Hover;
    use serde_json::{Value, json};

    use super::*;

    fn markdown(answer: &Value) -> String {
        let hover: Hover = serde_json::from_value(answer.clone()).expect("a hover");
        hover_markdown(hover.contents)
    }

    fn range() -> Value {
        json!({"start": {"line": 6, "character": 13}, "end": {"line": 6, "character": 22}})
    }

    #[test]
    fn typescript_language_server_markup_keeps_its_documentation() {
        // What typescript-language-server answers for a documented `const`.
        let value = "```typescript\nconst loggedUrl: (url: string) => string\n```\n\nA request's address as logs show it.\n\n*@param* `url` \u{2014} the address as received\n\n*@returns* \u{2014} the address that is safe to log";
        let answer = json!({"contents": {"kind": "markdown", "value": value}, "range": range()});
        assert_eq!(markdown(&answer), value);
    }

    #[test]
    fn older_typescript_servers_answer_with_marked_strings() {
        let answer = json!({"contents": [
            {"language": "typescript", "value": "const loggedUrl: (url: string) => string"},
            "A request's address as logs show it.",
            "*@param* `url` \u{2014} the address as received",
        ]});
        assert_eq!(
            markdown(&answer),
            "```typescript\nconst loggedUrl: (url: string) => string\n```\n\n---\n\nA request's address as logs show it.\n\n*@param* `url` \u{2014} the address as received"
        );
    }

    #[test]
    fn a_single_marked_string_or_pair_is_one_part() {
        assert_eq!(markdown(&json!({"contents": "**bold**"})), "**bold**");
        assert_eq!(
            markdown(&json!({"contents": {"language": "rust", "value": "fn main()"}})),
            "```rust\nfn main()\n```"
        );
    }

    #[test]
    fn pyright_markup_passes_through() {
        let value = "```python\n(function) def add(a: int, b: int) -> int\n```\n---\nAdds two numbers.\n\n#### Parameters\n\n- `a`: the first";
        let answer = json!({"contents": {"kind": "markdown", "value": value}});
        assert_eq!(markdown(&answer), value);
    }

    #[test]
    fn gopls_markup_passes_through() {
        let value = "```go\nfunc Add(a int, b int) int\n```\n\n---\n\nAdd returns the sum.\n\n\n[`p.Add` on pkg.go.dev](https://pkg.go.dev/example.com/p#Add)";
        let answer = json!({"contents": {"kind": "markdown", "value": value}, "range": range()});
        assert_eq!(markdown(&answer), value);
    }

    #[test]
    fn rust_analyzer_markup_passes_through() {
        let value = "```rust\nsnip::lexer\n```\n\n```rust\npub fn add(a: u32, b: u32) -> u32\n```\n\n---\n\nAdds two numbers.\n\n# Examples\n\n```rust\nassert_eq!(add(1, 2), 3);\n```\n\n---\n\nsize = 0, align = 0x1";
        let answer = json!({"contents": {"kind": "markdown", "value": value}});
        assert_eq!(markdown(&answer), value);
    }

    #[test]
    fn plain_text_is_escaped_and_keeps_its_breaks() {
        let answer =
            json!({"contents": {"kind": "plaintext", "value": "a_b *c*\nsecond line\n\n[x] `y`"}});
        assert_eq!(
            markdown(&answer),
            "a\\_b \\*c\\*\\\nsecond line\n\n\\[x\\] \\`y\\`"
        );
    }

    #[test]
    fn empty_parts_are_dropped() {
        let answer =
            json!({"contents": ["", {"language": "go", "value": "var x int"}, "  ", "Docs."]});
        assert_eq!(markdown(&answer), "```go\nvar x int\n```\n\n---\n\nDocs.");
        assert_eq!(markdown(&json!({"contents": []})), "");
    }

    #[test]
    fn code_with_backquotes_gets_a_longer_fence() {
        let answer = json!({"contents": {"language": "md", "value": "a ``` b"}});
        assert_eq!(markdown(&answer), "````md\na ``` b\n````");
    }
}
