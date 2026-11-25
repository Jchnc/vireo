//! The files that configure things: YAML, formatted by `pretty_yaml`, whose output agrees with
//! Prettier's, and TOML, by `taplo`, which Prettier does not format at all. Neither is allowed
//! to change a word, so the letters and digits of the result are compared with those of the
//! text.

use crate::{Error, Language, Options, Quotes};

pub fn format(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    let formatted = match language {
        Language::Yaml => yaml(text, options)?,
        Language::Toml => toml(text, options)?,
        _ => {
            return Err(Error::Unsafe(format!(
                "{} is not a configuration format",
                language.name()
            )));
        }
    };
    if words(text) != words(&formatted) {
        return Err(Error::Unsafe("its words differ".to_owned()));
    }
    Ok(formatted)
}

/// The letters and digits of `text`, in order: what formatting must not change.
fn words(text: &str) -> Vec<char> {
    text.chars().filter(|ch| ch.is_alphanumeric()).collect()
}

fn yaml(text: &str, options: &Options) -> Result<String, Error> {
    use pretty_yaml::config::{FormatOptions, LineBreak};
    let mut formatting = FormatOptions::default();
    formatting.layout.print_width = options.print_width;
    formatting.layout.indent_width = options.indent_columns().clamp(1, 16);
    formatting.layout.line_break = LineBreak::Lf;
    formatting.language.quotes = match options.quotes {
        Quotes::Double => pretty_yaml::config::Quotes::PreferDouble,
        Quotes::Single => pretty_yaml::config::Quotes::PreferSingle,
    };
    pretty_yaml::format_text(text, &formatting)
        .map_err(|err| Error::syntax_at(text, err.offset(), err.message()))
}

fn toml(text: &str, options: &Options) -> Result<String, Error> {
    let parse = taplo::parser::parse(text);
    if let Some(error) = parse.errors.first() {
        let at = usize::from(error.range.start());
        return Err(Error::syntax_at(text, at, error.message.clone()));
    }
    let formatting = taplo::formatter::Options {
        column_width: options.print_width,
        indent_string: options.indent_unit(),
        allowed_blank_lines: 1,
        ..taplo::formatter::Options::default()
    };
    let formatted = taplo::formatter::format(text, formatting);
    if !taplo::parser::parse(&formatted).errors.is_empty() {
        return Err(Error::Unsafe("the result does not parse".to_owned()));
    }
    Ok(formatted)
}
