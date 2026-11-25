//! JavaScript, TypeScript, CSS, HTML and Markdown, formatted by Biome's formatters.
//!
//! Biome's output agrees with Prettier's on all but a few lines of a large corpus, which is
//! what projects expect, and it is as fast as the file is long. The result is parsed again, and
//! the words of HTML and Markdown are compared, so that nothing that goes wrong in a formatter
//! reaches the file.

use biome_formatter::{IndentStyle, IndentWidth, LineWidth};
use biome_languages::css::CssFileSource;
use biome_languages::html::HtmlFileSource;
use biome_languages::javascript::JsFileSource;

use crate::{ArrowParens, Error, Indent, Language, Options, Quotes, Semicolons, TrailingCommas};

pub fn format(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    let formatted = match language {
        Language::JavaScript | Language::Jsx | Language::TypeScript | Language::Tsx => {
            javascript(language, text, options)?
        }
        Language::Css => css(text, options)?,
        Language::Html => html(text, options)?,
        Language::Markdown => markdown(text, options)?,
        Language::Xml | Language::Json | Language::Jsonc | Language::Yaml | Language::Toml => {
            return Err(Error::Unsafe(format!(
                "{} is not formatted by Biome",
                language.name()
            )));
        }
    };
    if matches!(language, Language::Html | Language::Markdown)
        && letters(text) != letters(&formatted)
    {
        return Err(Error::Unsafe("its words differ".to_owned()));
    }
    Ok(formatted)
}

/// The letters of `text`, in order and in lower case: what formatting must not change in
/// languages whose formatters rewrite punctuation and numbers.
fn letters(text: &str) -> Vec<char> {
    text.chars()
        .filter(|ch| ch.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect()
}

fn indent(options: &Options) -> (IndentStyle, IndentWidth) {
    let style = match options.indent {
        Indent::Spaces(_) => IndentStyle::Space,
        Indent::Tabs => IndentStyle::Tab,
    };
    let width = IndentWidth::try_from(options.clamped_indent_width()).unwrap_or_default();
    (style, width)
}

fn width(options: &Options) -> LineWidth {
    LineWidth::try_from(options.clamped_width()).unwrap_or_default()
}

/// The first error of a parse as a syntax error of `text`.
macro_rules! syntax_error {
    ($text:expr, $parse:expr) => {{
        let first = $parse.diagnostics().first();
        let offset = first
            .and_then(|diagnostic| diagnostic.span())
            .map_or(0, |span| u32::from(span.start()) as usize);
        let message = first.map_or_else(
            || "the file does not parse".to_owned(),
            |diagnostic| diagnostic.message.to_string(),
        );
        Error::syntax_at($text, offset, message)
    }};
}

/// The code of a formatted syntax tree.
macro_rules! code {
    ($formatted:expr) => {
        $formatted
            .map_err(|err| Error::Unsafe(err.to_string()))?
            .print()
            .map_err(|err| Error::Unsafe(err.to_string()))?
            .into_code()
    };
}

fn javascript(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    use biome_formatter::QuoteStyle;
    use biome_js_formatter::context::{
        ArrowParentheses, JsFormatOptions, Semicolons as JsSemicolons,
        trailing_commas::TrailingCommas as JsCommas,
    };
    let source = match language {
        Language::TypeScript => JsFileSource::ts(),
        Language::Tsx => JsFileSource::tsx(),
        // JSX is written in files that are called JavaScript, so those may have it.
        _ => JsFileSource::jsx(),
    };
    let parse = biome_js_parser::parse(text, source, biome_js_parser::JsParserOptions::default());
    if parse.has_errors() {
        return Err(syntax_error!(text, parse));
    }
    let (style, indent_width) = indent(options);
    let quote = match options.quotes {
        Quotes::Double => QuoteStyle::Double,
        Quotes::Single => QuoteStyle::Single,
    };
    let formatting = JsFormatOptions::new(source)
        .with_indent_style(style)
        .with_indent_width(indent_width)
        .with_line_width(width(options))
        .with_quote_style(quote)
        .with_semicolons(match options.semicolons {
            Semicolons::Always => JsSemicolons::Always,
            Semicolons::AsNeeded => JsSemicolons::AsNeeded,
        })
        .with_trailing_commas(match options.trailing_commas {
            TrailingCommas::Auto | TrailingCommas::All => JsCommas::All,
            TrailingCommas::Es5 => JsCommas::Es5,
            TrailingCommas::None => JsCommas::None,
        })
        .with_arrow_parentheses(match options.arrow_parens {
            ArrowParens::Always => ArrowParentheses::Always,
            ArrowParens::AsNeeded => ArrowParentheses::AsNeeded,
        })
        .with_bracket_spacing(options.bracket_spacing.into());
    let formatted = code!(biome_js_formatter::format_node(
        formatting,
        &parse.syntax(),
        Vec::new()
    ));
    let again = biome_js_parser::parse(
        &formatted,
        source,
        biome_js_parser::JsParserOptions::default(),
    );
    if again.has_errors() {
        return Err(Error::Unsafe("the result does not parse".to_owned()));
    }
    Ok(formatted)
}

fn css(text: &str, options: &Options) -> Result<String, Error> {
    use biome_css_formatter::context::CssFormatOptions;
    let source = CssFileSource::css();
    let parse =
        biome_css_parser::parse_css(text, source, biome_css_parser::CssParserOptions::default());
    if parse.has_errors() {
        return Err(syntax_error!(text, parse));
    }
    let (style, indent_width) = indent(options);
    let formatting = CssFormatOptions::new(source)
        .with_indent_style(style)
        .with_indent_width(indent_width)
        .with_line_width(width(options))
        .with_quote_style(match options.quotes {
            Quotes::Double => biome_formatter::QuoteStyle::Double,
            Quotes::Single => biome_formatter::QuoteStyle::Single,
        });
    let formatted = code!(biome_css_formatter::format_node(
        formatting,
        &parse.syntax()
    ));
    let again = biome_css_parser::parse_css(
        &formatted,
        source,
        biome_css_parser::CssParserOptions::default(),
    );
    if again.has_errors() {
        return Err(Error::Unsafe("the result does not parse".to_owned()));
    }
    Ok(formatted)
}

fn html(text: &str, options: &Options) -> Result<String, Error> {
    use biome_html_formatter::context::{HtmlFormatOptions, SelfCloseVoidElements};
    let parse =
        biome_html_parser::parse_html(text, biome_html_parser::HtmlParserOptions::default());
    if parse.has_errors() {
        return Err(syntax_error!(text, parse));
    }
    let (style, indent_width) = indent(options);
    let formatting = HtmlFormatOptions::new(HtmlFileSource::html())
        .with_indent_style(style)
        .with_indent_width(indent_width)
        .with_line_width(width(options))
        .with_self_close_void_elements(SelfCloseVoidElements::Always);
    let formatted = code!(biome_html_formatter::format_node(
        formatting,
        &parse.syntax(),
        Vec::new()
    ));
    if biome_html_parser::parse_html(&formatted, biome_html_parser::HtmlParserOptions::default())
        .has_errors()
    {
        return Err(Error::Unsafe("the result does not parse".to_owned()));
    }
    Ok(formatted)
}

fn markdown(text: &str, options: &Options) -> Result<String, Error> {
    use biome_markdown_formatter::context::MdFormatOptions;
    let (front_matter, body) = split_front_matter(text);
    let parse = biome_markdown_parser::parse_markdown(
        body,
        biome_markdown_parser::MarkdownParserOptions::default(),
    );
    let (style, indent_width) = indent(options);
    let formatting = MdFormatOptions::default()
        .with_indent_style(style)
        .with_indent_width(indent_width)
        .with_line_width(width(options));
    let formatted = code!(biome_markdown_formatter::format_node(
        formatting,
        &parse.syntax(),
        Vec::new()
    ));
    Ok(if front_matter.is_empty() {
        formatted
    } else if formatted.trim().is_empty() {
        front_matter.to_owned()
    } else {
        format!("{front_matter}\n{formatted}")
    })
}

/// The front matter at the start of a Markdown file, from `---` or `+++` to the same line
/// again, and the rest. Markdown formatters take front matter for a heading.
fn split_front_matter(text: &str) -> (&str, &str) {
    for fence in ["---", "+++"] {
        let Some(rest) = text
            .strip_prefix(fence)
            .and_then(|rest| rest.strip_prefix('\n'))
        else {
            continue;
        };
        let mut at = fence.len() + 1;
        for line in rest.split_inclusive('\n') {
            at += line.len();
            if line.trim_end() == fence {
                return (&text[..at], &text[at..]);
            }
        }
    }
    ("", text)
}
