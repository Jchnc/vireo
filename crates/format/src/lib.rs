//! Formatters that run inside Vireo, so that files of these kinds format
//! without a tool installed on the machine.
//!
//! [`format`] takes the text of a file and the [`Options`] to follow and
//! gives back the text formatted, or an [`Error`] that says where the file
//! does not parse; a file that does not parse is never touched. [`diff()`]
//! turns the two texts into the smallest edits that change one into the
//! other, grouped by the lines they touch, so that the editor can apply them
//! as one undo step and keep the cursor, the selections and the marks where
//! they were, and so that only the edits of a selection can be applied.
//!
//! XML, JSON (with comments), Less and Sass are written here, and SQL is formatted by `sqlformat`.
//! JavaScript, TypeScript, CSS, SCSS, HTML, Vue, Svelte and Markdown are formatted by Biome's crates, whose output agrees with
//! Prettier's on nearly every line, and the scripts and styles of HTML, Vue and Svelte by the
//! formatters of their languages; YAML by `pretty_yaml`, which agrees too, and TOML by `taplo`.
//! [`config`] reads the options a project already has in its `.prettierrc`, `biome.json` or
//! `dprint.json`, running a configuration that is a program with Node when it is allowed to,
//! and [`external`] runs the `prettier` or `biome` a project has installed.
//!
//! Every formatter checks its own work: the result must parse again, and
//! the XML and JSON ones must also hold exactly the same content as what
//! they were given.

mod biome;
pub mod config;
mod data;
mod diff;
mod error;
pub mod external;
mod job;
mod json;
mod language;
mod less;
mod options;
mod sass;
mod sql;
mod text;
mod xml;

pub use diff::{Change, Edit, apply, changes_in, diff, edits};
pub use error::Error;
pub use job::{Engine, Job, run};
pub use language::{Language, XML_EXTENSIONS};
pub use options::{ArrowParens, Indent, Options, Quotes, Semicolons, TrailingCommas};

/// Formats `text`, a file of `language`, following `options`.
///
/// Lines end with `\n` in the result whatever they ended with in `text`. A formatter that panics
/// on a text it was not made for is an error like any other, not the end of the program.
pub fn format(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    let text = text.replace("\r\n", "\n");
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        dispatch(language, &text, options)
    }))
    .unwrap_or_else(|_| Err(Error::Unsafe("the formatter failed".to_owned())))
}

/// Formats `text` with the formatter of `language`. The formatters that are not Vireo's own, and
/// that are younger, are asked a second time, since a result that formatting changes again is
/// not one to write: it is a mistake of theirs, which shows on text that is almost right.
fn dispatch(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    let formatted = once(language, text, options)?;
    let to_check = matches!(
        language,
        Language::Html
            | Language::Vue
            | Language::Svelte
            | Language::Less
            | Language::Sass
            | Language::Markdown
            | Language::Yaml
            | Language::Toml
            | Language::Sql
    );
    if to_check && once(language, &formatted, options).as_deref() != Ok(&formatted) {
        return Err(Error::Unsafe("formatting its result changes it".to_owned()));
    }
    Ok(formatted)
}

fn once(language: Language, text: &str, options: &Options) -> Result<String, Error> {
    match language {
        Language::Xml => xml::format(text, options),
        Language::Json => json::format(text, false, options),
        Language::Jsonc => json::format(text, true, options),
        Language::JavaScript
        | Language::Jsx
        | Language::TypeScript
        | Language::Tsx
        | Language::Css
        | Language::Scss
        | Language::Less
        | Language::Sass
        | Language::Html
        | Language::Vue
        | Language::Svelte
        | Language::Markdown => biome::format(language, text, options),
        Language::Yaml | Language::Toml => data::format(language, text, options),
        Language::Sql => sql::format(text, options),
    }
}

/// Formats `text` and returns the changes that turn it into the result; none
/// when it is formatted already.
pub fn format_changes(
    language: Language,
    text: &str,
    options: &Options,
) -> Result<Vec<Change>, Error> {
    let formatted = format(language, text, options)?;
    Ok(diff(text, &formatted))
}
