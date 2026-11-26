//! HTML, Vue and Svelte files.
//!
//! Biome's HTML formatter lays out the markup. What is written in the `<script>` and `<style>`
//! blocks is formatted by the formatters of those languages and put where the markup puts it,
//! so that its lines are broken to the width that is left of them once they are indented. A
//! block in a language none of them knows stays as it is written, moved as a whole. `class`
//! attributes lose the spaces in them and around them, as Prettier takes them out.

use std::collections::HashMap;

use biome_formatter::rowan::prelude::*;
use biome_formatter::{SimpleFormatContext, SimpleFormatOptions, write};
use biome_html_formatter::context::{HtmlFormatOptions, SelfCloseVoidElements};
use biome_html_syntax::{
    AnyHtmlAttribute, AnyHtmlContent, AnyHtmlElement, HtmlAttribute, HtmlElement, ScriptType,
};
use biome_languages::css::{
    CssEmbeddingKind, CssFileSource, EmbeddingHtmlKind, EmbeddingStyleApplicability,
};
use biome_languages::html::HtmlFileSource;
use biome_languages::javascript::JsFileSource;
use biome_rowan::{AstNode, AstNodeList, TextRange, TextSize};

use super::{css_options, css_parser_options, indent, js_options, slashes, width};
use crate::{Error, Language, Options, json};

/// What stands for `scss` and `sass` in the `lang` of a `<style>` while the markup is formatted:
/// Biome leaves the content of those alone, and any other language it hands over.
const DISGUISED: [(&str, &str); 2] = [("scss", "vireo-scss"), ("sass", "vireo-sass")];

/// What a block holds.
enum Content {
    /// JavaScript or TypeScript.
    Script(JsFileSource),
    /// JSON, as an import map or data is.
    Json,
    /// CSS or SCSS, as the markup file it is in reads it.
    Style(CssFileSource),
    /// Less.
    Less,
    /// Anything else, which is moved and not changed.
    Other,
}

/// A `<script>` or `<style>` and where its text is.
struct Block {
    range: TextRange,
    content: Content,
}

pub fn format(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    // Static site generators put front matter before the markup, which stays as it is.
    let (front_matter, body) = match language {
        Language::Html => super::split_front_matter(text),
        _ => ("", text),
    };
    let formatted = body_of(language, body, options)?;
    Ok(if front_matter.is_empty() {
        formatted
    } else if formatted.trim().is_empty() {
        front_matter.to_owned()
    } else {
        std::format!("{front_matter}\n{formatted}")
    })
}

fn body_of(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    let source = match language {
        Language::Vue => HtmlFileSource::vue(),
        Language::Svelte => HtmlFileSource::svelte(),
        _ => HtmlFileSource::html(),
    };
    let tidy = tidy(text, source)?;
    let text = tidy.text.as_deref().unwrap_or(text);
    let parsed = parse(text, source);
    if parsed.has_errors() {
        return Err(syntax_error!(text, parsed));
    }
    let root = parsed.syntax();
    let mut documents = HashMap::new();
    let mut styles = Vec::new();
    for block in blocks(&root, source) {
        let code = &text[usize::from(block.range.start())..usize::from(block.range.end())];
        documents.insert(block.range, document(&block, code, text, options)?);
        if let Content::Style(css) = block.content {
            styles.push((css, code));
        }
    }
    let (style, indent_width) = indent(options);
    let formatting = HtmlFormatOptions::new(source)
        .with_indent_style(style)
        .with_indent_width(indent_width)
        .with_line_width(width(options))
        .with_indent_script_and_style((language != Language::Vue).into())
        .with_self_close_void_elements(SelfCloseVoidElements::Always);
    let mut formatted =
        biome_html_formatter::format_node(formatting, &root, documents.keys().copied().collect())
            .map_err(|err| Error::Unsafe(err.to_string()))?;
    if !documents.is_empty() {
        formatted.format_embedded(|range| documents.get(&range).cloned());
        formatted.propagate_expand();
    }
    let mut code = formatted
        .print()
        .map_err(|err| Error::Unsafe(err.to_string()))?
        .into_code();
    code = keep_slashes(code, &styles, source);
    for (language, disguise) in DISGUISED {
        if tidy.disguised {
            code = code.replace(disguise, language);
        }
    }
    if parse(&code, source).has_errors() {
        return Err(Error::Unsafe("the result does not parse".to_owned()));
    }
    Ok(code)
}

/// `code`, the markup that was made, with the slashes of its styles spaced as they were written
/// in `styles`, the code of each of them before it was formatted.
fn keep_slashes(code: String, styles: &[(CssFileSource, &str)], source: HtmlFileSource) -> String {
    if styles.is_empty() {
        return code;
    }
    let parsed = parse(&code, source);
    let made: Vec<Block> = blocks(&parsed.syntax(), source)
        .into_iter()
        .filter(|block| matches!(block.content, Content::Style(_)))
        .collect();
    if parsed.has_errors() || made.len() != styles.len() {
        return code;
    }
    let mut kept = code.clone();
    for (block, (css, written)) in made.iter().zip(styles).rev() {
        let range = usize::from(block.range.start())..usize::from(block.range.end());
        let restored = slashes::restore(written, &code[range.clone()], *css);
        kept.replace_range(range, &restored);
    }
    kept
}

fn parse(text: &str, source: HtmlFileSource) -> biome_html_parser::HtmlParse {
    biome_html_parser::parse_html(text, biome_html_parser::HtmlParserOptions::from(&source))
}

/// The text with what is tidied before it is formatted.
struct Tidy {
    /// The tidied text, when anything was.
    text: Option<String>,
    /// Whether the language of a style was disguised.
    disguised: bool,
}

/// Takes the spaces out of the names of `class` attributes, and disguises the styles that
/// Biome would not hand over.
fn tidy(text: &str, source: HtmlFileSource) -> Result<Tidy, Error> {
    let parse = parse(text, source);
    if parse.has_errors() {
        return Err(syntax_error!(text, parse));
    }
    let mut edits: Vec<(TextRange, String)> = Vec::new();
    let mut disguised = false;
    for node in parse.syntax().descendants() {
        if let Some(attribute) = HtmlAttribute::cast_ref(&node) {
            edits.extend(tidy_class(&attribute));
        } else if let Some(element) = HtmlElement::cast_ref(&node)
            && element.is_sass_lang()
            && let Some((range, value)) = attribute_value(&element, "lang")
            && let Some((_, disguise)) = DISGUISED
                .iter()
                .find(|(language, _)| value.eq_ignore_ascii_case(language))
        {
            disguised = true;
            edits.push((range, (*disguise).to_owned()));
        }
    }
    if edits.is_empty() {
        return Ok(Tidy {
            text: None,
            disguised,
        });
    }
    edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start()));
    let mut tidy = text.to_owned();
    for (range, replacement) in edits {
        tidy.replace_range(
            usize::from(range.start())..usize::from(range.end()),
            &replacement,
        );
    }
    Ok(Tidy {
        text: Some(tidy),
        disguised,
    })
}

/// The change that takes the extra spaces out of a `class` attribute, if it has any.
fn tidy_class(attribute: &HtmlAttribute) -> Option<(TextRange, String)> {
    let name = attribute.name().ok()?.value_token().ok()?;
    if !name.text_trimmed().eq_ignore_ascii_case("class") {
        return None;
    }
    let (range, value) = value_of(attribute)?;
    // What is in braces is the template's, whose spaces are its own.
    if value.contains(['{', '}']) {
        return None;
    }
    let tidy = value.split_whitespace().collect::<Vec<_>>().join(" ");
    (tidy != value).then_some((range, tidy))
}

/// The text inside the quotes of the value of `attribute` and where it is.
fn value_of(attribute: &HtmlAttribute) -> Option<(TextRange, String)> {
    let initializer = attribute.initializer()?.value().ok()?;
    let token = initializer.as_html_string()?.value_token().ok()?;
    let text = token.text_trimmed();
    let inner = text
        .strip_prefix(['"', '\''])
        .and_then(|text| text.strip_suffix(['"', '\'']))?;
    let range = token.text_trimmed_range();
    Some((
        TextRange::new(
            range.start() + TextSize::from(1),
            range.end() - TextSize::from(1),
        ),
        inner.to_owned(),
    ))
}

/// The value of the attribute `name` of `element`, where it is.
fn attribute_value(element: &HtmlElement, name: &str) -> Option<(TextRange, String)> {
    match element.find_attribute_by_name(name)? {
        AnyHtmlAttribute::HtmlAttribute(attribute) => value_of(&attribute),
        _ => None,
    }
}

/// The scripts and styles of the file that have a content.
fn blocks(root: &biome_html_syntax::HtmlSyntaxNode, source: HtmlFileSource) -> Vec<Block> {
    root.descendants()
        .filter_map(HtmlElement::cast)
        .filter_map(|element| {
            let content = content_of(&element, source)?;
            let range = element.children().iter().find_map(|child| match child {
                AnyHtmlElement::AnyHtmlContent(AnyHtmlContent::HtmlEmbeddedContent(code)) => {
                    Some(code.range())
                }
                _ => None,
            })?;
            Some(Block { range, content })
        })
        .collect()
}

/// How the style `element` of a `source` file is read: Vue and Svelte take pseudo-classes of
/// their own, which only styles that are scoped to the component need.
fn style_embedding(element: &HtmlElement, source: HtmlFileSource) -> CssEmbeddingKind {
    let applicability = if element.is_style_scoped("scoped") || source.is_svelte() {
        EmbeddingStyleApplicability::Local
    } else {
        EmbeddingStyleApplicability::Global
    };
    CssEmbeddingKind::Html(if source.is_vue() {
        EmbeddingHtmlKind::Vue { applicability }
    } else if source.is_svelte() {
        EmbeddingHtmlKind::Svelte { applicability }
    } else {
        EmbeddingHtmlKind::Html
    })
}

/// What the script or style `element` holds, when Biome hands it over.
fn content_of(element: &HtmlElement, source: HtmlFileSource) -> Option<Content> {
    let lang = attribute_value(element, "lang").map_or_else(String::new, |(_, lang)| lang);
    if element.is_supported_script_tag() {
        return Some(match element.get_script_type()? {
            ScriptType::JSON | ScriptType::ImportMap => Content::Json,
            _ => match lang.to_ascii_lowercase().as_str() {
                "" | "js" | "jsx" | "javascript" => Content::Script(JsFileSource::jsx()),
                "ts" | "typescript" => Content::Script(JsFileSource::ts()),
                "tsx" => Content::Script(JsFileSource::tsx()),
                _ => Content::Other,
            },
        });
    }
    if element.is_supported_style_tag() {
        let embedding = style_embedding(element, source);
        return Some(match lang.to_ascii_lowercase().as_str() {
            "" | "css" => Content::Style(CssFileSource::css().with_embedding_kind(embedding)),
            "vireo-scss" => Content::Style(CssFileSource::scss().with_embedding_kind(embedding)),
            "less" => Content::Less,
            _ => Content::Other,
        });
    }
    None
}

/// The formatted content of `block` as a document to put in the markup. `whole` is the text
/// of the file, for where a mistake is.
fn document(block: &Block, code: &str, whole: &str, options: &Options) -> Result<Document, Error> {
    let base = usize::from(block.range.start());
    match &block.content {
        Content::Script(source) => {
            let parse =
                biome_js_parser::parse(code, *source, biome_js_parser::JsParserOptions::default());
            if parse.has_errors() {
                return Err(syntax_error!(whole, parse, base));
            }
            let formatted = biome_js_formatter::format_node(
                js_options(*source, options),
                &parse.syntax(),
                Vec::new(),
            )
            .map_err(|err| Error::Unsafe(err.to_string()))?;
            Ok(formatted.into_document())
        }
        Content::Style(source) => {
            let source = *source;
            let parse = biome_css_parser::parse_css(code, source, css_parser_options(source));
            if parse.has_errors() {
                return Err(syntax_error!(whole, parse, base));
            }
            let formatted =
                biome_css_formatter::format_node(css_options(source, options), &parse.syntax())
                    .map_err(|err| Error::Unsafe(err.to_string()))?;
            Ok(formatted.into_document())
        }
        Content::Json => Ok(match json::format(code, true, options) {
            Ok(formatted) => lines(&formatted),
            Err(_) => lines(&dedent(code)),
        }),
        Content::Less => Ok(match crate::less::format(code, options) {
            Ok(formatted) => lines(&formatted),
            Err(_) => lines(&dedent(code)),
        }),
        Content::Other => Ok(lines(&dedent(code))),
    }
}

/// `code` without the blank lines around it and the indentation all its lines share.
fn dedent(code: &str) -> String {
    let lines: Vec<&str> = code.lines().collect();
    let first = lines.iter().position(|line| !line.trim().is_empty());
    let last = lines.iter().rposition(|line| !line.trim().is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        return String::new();
    };
    let lines = &lines[first..=last];
    let mut shared: Option<&str> = None;
    for line in lines.iter().filter(|line| !line.trim().is_empty()) {
        let indent = &line[..line.len() - line.trim_start().len()];
        shared = Some(match shared {
            None => indent,
            Some(shared) => {
                let common = shared
                    .bytes()
                    .zip(indent.bytes())
                    .take_while(|(a, b)| a == b)
                    .count();
                &shared[..common]
            }
        });
    }
    let shared = shared.unwrap_or_default().len();
    lines
        .iter()
        .map(|line| line.get(shared..).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The lines of `code` as a document: each on a line of its own, indented as the markup is.
fn lines(code: &str) -> Document {
    let content = format_with(|f| {
        let mut blank = false;
        let mut first = true;
        for line in code.lines() {
            if line.trim().is_empty() {
                blank = true;
                continue;
            }
            if !first {
                if blank {
                    write!(f, [empty_line()])?;
                } else {
                    write!(f, [hard_line_break()])?;
                }
            }
            write!(f, [text(line.trim_end(), None)])?;
            blank = false;
            first = false;
        }
        Ok(())
    });
    biome_formatter::format!(
        SimpleFormatContext::<RowanSource>::from_options(SimpleFormatOptions::default()),
        [content]
    )
    .map_or_else(
        |_| Document::from(Vec::new()),
        biome_formatter::Formatted::into_document,
    )
}
