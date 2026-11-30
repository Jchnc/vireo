//! The snippets an extension ships: a TOML file for each language, listed in the manifest.
//!
//! ```toml
//! [[snippet]]
//! name = "Callout"
//! prefix = "callout"
//! description = "A highlighted note"
//! body = """
//! > **${1|Note,Tip,Warning|}**: ${2:text}
//! $0"""
//! ```
//!
//! `prefix` is what is typed to get the snippet: one word, or a list of them. `body` is the
//! text, written as snippets are everywhere in Vireo: `$1` and `${1:default}` are the places
//! the cursor visits with Tab, `${1|a,b|}` offers a choice, `$0` is where it ends, and
//! variables such as `$TM_FILENAME` stand for the file.

use std::collections::HashSet;

use serde::Deserialize;

/// The most snippets one file may hold.
const MAX_SNIPPETS: usize = 2_000;

/// A snippet an extension ships.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// What the completion list calls it.
    pub name: String,
    /// What is typed to get it.
    pub prefixes: Vec<String>,
    /// The text, with its placeholders.
    pub body: String,
    /// What it is for, shown beside its name.
    pub description: String,
}

/// The snippets of one file, and the language they are for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetSet {
    /// The language, as the manifest names it.
    pub language: String,
    /// The snippets, in the order of the file.
    pub snippets: Vec<Snippet>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    snippet: Vec<Raw>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    name: String,
    prefix: Lines,
    body: Lines,
    #[serde(default)]
    description: String,
}

/// A text, or a list of lines to join.
#[derive(Deserialize)]
#[serde(untagged)]
enum Lines {
    One(String),
    Many(Vec<String>),
}

impl Lines {
    fn into_list(self) -> Vec<String> {
        match self {
            Self::One(text) => vec![text],
            Self::Many(list) => list,
        }
    }
}

/// Reads the snippets of a file.
///
/// # Errors
///
/// A sentence that says what is wrong and, when it is known, on which line.
pub fn parse_snippets(source: &str) -> Result<Vec<Snippet>, String> {
    let file: File = toml::from_str(source).map_err(|error| {
        let line = error.span().and_then(|span| {
            let head = source.get(..span.start)?;
            Some(head.matches('\n').count() + 1)
        });
        match line {
            Some(line) => format!("line {line}: {}", error.message()),
            None => error.message().to_owned(),
        }
    })?;
    if file.snippet.len() > MAX_SNIPPETS {
        return Err(format!("a file may hold at most {MAX_SNIPPETS} snippets"));
    }
    let mut seen = HashSet::new();
    let mut snippets = Vec::new();
    for raw in file.snippet {
        let name = raw.name.trim().to_owned();
        if name.is_empty() {
            return Err("a snippet needs a `name`".to_owned());
        }
        if !seen.insert(name.clone()) {
            return Err(format!("snippet `{name}` is listed twice"));
        }
        let prefixes = raw.prefix.into_list();
        if prefixes.is_empty() || prefixes.iter().any(|prefix| prefix.trim().is_empty()) {
            return Err(format!("snippet `{name}` needs a non-empty `prefix`"));
        }
        if prefixes
            .iter()
            .any(|prefix| prefix.contains(char::is_whitespace))
        {
            return Err(format!(
                "the `prefix` of snippet `{name}` must be one word, without spaces"
            ));
        }
        let body = raw.body.into_list().join("\n");
        if body.is_empty() {
            return Err(format!("snippet `{name}` needs a non-empty `body`"));
        }
        snippets.push(Snippet {
            name,
            prefixes,
            body,
            description: raw.description.trim().to_owned(),
        });
    }
    Ok(snippets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_and_a_body_may_be_text_or_lists() {
        let found = parse_snippets(
            r#"
            [[snippet]]
            name = "Callout"
            prefix = ["callout", "note"]
            body = ["> ${1:text}", "$0"]
            description = " A note "

            [[snippet]]
            name = "Rule"
            prefix = "hr"
            body = "---"
            "#,
        )
        .unwrap();
        assert_eq!(found[0].prefixes, ["callout", "note"]);
        assert_eq!(found[0].body, "> ${1:text}\n$0");
        assert_eq!(found[0].description, "A note");
        assert_eq!(found[1].prefixes, ["hr"]);
        assert_eq!(found[1].description, "");
    }

    #[test]
    fn an_empty_file_has_no_snippets() {
        assert_eq!(parse_snippets("").unwrap(), []);
    }

    #[test]
    fn mistakes_say_what_is_wrong_and_where() {
        let error =
            parse_snippets("[[snippet]]\nname = \"a\"\nprefix = \"a\"\nbody = 3\n").unwrap_err();
        assert!(error.starts_with("line 4"), "{error}");
        let error = parse_snippets("[[snippet]]\nname = \"a\"\nprefix = \"a b\"\nbody = \"x\"\n")
            .unwrap_err();
        assert!(error.contains("one word"), "{error}");
        let twice = "[[snippet]]\nname = \"a\"\nprefix = \"a\"\nbody = \"x\"\n\
                     [[snippet]]\nname = \"a\"\nprefix = \"b\"\nbody = \"y\"\n";
        assert!(parse_snippets(twice).unwrap_err().contains("twice"));
        let error =
            parse_snippets("[[snippet]]\nname = \"a\"\nprefix = \"a\"\nbody = \"\"\n").unwrap_err();
        assert!(error.contains("`body`"), "{error}");
    }

    #[test]
    fn unknown_keys_are_refused() {
        let error = parse_snippets(
            "[[snippet]]\nname = \"a\"\nprefix = \"a\"\nbody = \"x\"\nscope = \"y\"\n",
        )
        .unwrap_err();
        assert!(error.contains("scope"), "{error}");
    }
}
