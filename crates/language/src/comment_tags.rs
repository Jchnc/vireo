//! Comment tags: the word or sign a comment starts with, such as `TODO`,
//! `FIXME` or `!`, which an editor can tint and a list can collect.
//!
//! A comment is read as its delimiter, then what follows. The delimiter is
//! the opener of the language (`//`, `#`, `--`, `/*`), possibly followed by
//! the mark of a documentation comment (`///`, `//!`, `/**`), which is no tag
//! by itself. A tag is a word, matched whole and in capitals, or a sign that
//! is followed by a space, so that `#!/bin/sh` and `// *.rs` are no alerts.
//! A line of a block comment may begin with the star that decorates it.
//!
//! Everything here reads text only; which text is a comment is for the
//! syntax tree to say, except for [`find_in_line`], which looks for the
//! opener itself.

use crate::Language;

/// Openers tried for text of a language that is not known.
const GENERIC_OPENERS: [&str; 7] = ["<!--", "//", "/*", "--", "#", ";", "%"];

/// What the tag `//` stands for: the opener of the comment, written again
/// after a space, which is how code is commented out a second time.
pub const REPEATED_OPENER: &str = "//";

/// The delimiters that open a comment in some language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentSyntax<'a> {
    /// Without padding, the longest first, so `/*` is not read as `/`.
    openers: Vec<&'a str>,
}

impl<'a> CommentSyntax<'a> {
    /// The delimiters of `language`; those of any language when it has none
    /// of its own, since its comments are known to the syntax tree anyway.
    pub fn of(language: &'a Language) -> Self {
        let own = [
            language.line_comment(),
            language.block_comment().map(|(open, _)| open),
        ];
        Self::from_openers(own.into_iter().flatten().map(str::trim))
    }

    /// Delimiters for text of an unknown language: those of the common ones.
    pub fn generic() -> Self {
        Self::from_openers(GENERIC_OPENERS)
    }

    /// The syntax that opens comments with `openers`.
    pub fn from_openers(openers: impl IntoIterator<Item = &'a str>) -> Self {
        let mut openers: Vec<&str> = openers
            .into_iter()
            .filter(|opener| !opener.is_empty())
            .collect();
        openers.sort_by_key(|opener| std::cmp::Reverse(opener.len()));
        openers.dedup();
        if openers.is_empty() {
            return Self::generic();
        }
        Self { openers }
    }

    /// The opener `text` starts with.
    fn opener_of(&self, text: &str) -> Option<&'a str> {
        self.openers
            .iter()
            .copied()
            .find(|opener| text.starts_with(opener))
    }

    /// Whether a block comment decorates its lines with a star, as `/* */`.
    fn stars_lines(&self) -> bool {
        self.openers.contains(&"/*")
    }
}

/// A tag found at the start of a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tagged {
    /// Index in the list of tags that was looked through.
    pub tag: usize,
    /// Where the tag is in the text, in bytes.
    pub start: usize,
    pub end: usize,
}

/// The marks that turn an opener into the opener of a documentation comment.
fn doc_marks(opener: &str) -> &'static str {
    match opener {
        "//" => "/!",
        "/*" => "*!",
        "--" => "-",
        "#" => "#",
        ";" => ";",
        "%" => "%",
        _ => "",
    }
}

/// The tag a comment starts with, as the text of a comment that is known to
/// be one reads. `text` begins at the comment's opener, or anywhere inside a
/// block comment, where the line may begin with the star that decorates it.
/// The earliest of `tags` that matches wins.
pub fn tag_at<T: AsRef<str>>(text: &str, syntax: &CommentSyntax<'_>, tags: &[T]) -> Option<Tagged> {
    read(text, syntax, tags, true)
}

/// The tag of the comment a line of code or text holds, found from its opener,
/// for the lines a text search returns; a line that continues a block comment
/// counts when the language has such. The offsets are in `line`.
pub fn find_in_line<T: AsRef<str>>(
    line: &str,
    syntax: &CommentSyntax<'_>,
    tags: &[T],
) -> Option<Tagged> {
    let body = line.trim_start();
    if syntax.stars_lines()
        && body.starts_with('*')
        && !body.starts_with("*/")
        && let Some(found) = read(line, syntax, tags, true)
    {
        return Some(found);
    }
    line.char_indices()
        .filter(|(at, _)| syntax.opener_of(&line[*at..]).is_some() && !in_string(&line[..*at]))
        .find_map(|(at, _)| {
            let found = read(&line[at..], syntax, tags, false)?;
            Some(Tagged {
                start: found.start + at,
                end: found.end + at,
                ..found
            })
        })
}

/// Whether the end of `before` is inside a string, going by its double quotes: an opener
/// there starts no comment. Single quotes are left out, since they also mark lifetimes and
/// apostrophes.
fn in_string(before: &str) -> bool {
    let mut inside = false;
    let mut escaped = false;
    for ch in before.chars() {
        match ch {
            '\\' if inside => escaped = !escaped,
            '"' if !escaped => inside = !inside,
            _ => escaped = false,
        }
    }
    inside
}

fn read<T: AsRef<str>>(
    text: &str,
    syntax: &CommentSyntax<'_>,
    tags: &[T],
    lenient: bool,
) -> Option<Tagged> {
    let body = text.trim_start();
    let opener = syntax.opener_of(body);
    let mut rest = match opener {
        Some(opener) => &body[opener.len()..],
        None if lenient => match body.strip_prefix('*') {
            Some(after) if !after.starts_with('/') => after,
            _ => body,
        },
        None => return None,
    };
    // A documentation comment is not a tag, but its text may start with one.
    let documented = opener
        .and_then(|opener| {
            let mark = rest.chars().next()?;
            doc_marks(opener).contains(mark).then_some(mark)
        })
        .inspect(|mark| rest = &rest[mark.len_utf8()..])
        .is_some();
    let spaced = rest.starts_with(char::is_whitespace);
    let rest = rest.trim_start();
    let start = text.len() - rest.len();
    tags.iter().enumerate().find_map(|(index, tag)| {
        let len = length_of(tag.as_ref(), rest, opener, spaced, documented)?;
        Some(Tagged {
            tag: index,
            start,
            end: start + len,
        })
    })
}

/// How long `tag` is at the start of `rest`, when it is there.
fn length_of(
    tag: &str,
    rest: &str,
    opener: Option<&str>,
    spaced: bool,
    documented: bool,
) -> Option<usize> {
    if tag.is_empty() {
        return None;
    }
    if !rest.starts_with(tag) {
        // The repeated opener is spelled differently in each language.
        if tag != REPEATED_OPENER || !spaced || documented {
            return None;
        }
        return opener
            .filter(|opener| rest.starts_with(opener))
            .map(str::len);
    }
    let after = &rest[tag.len()..];
    let word = tag.chars().next().is_some_and(char::is_alphanumeric);
    let fits = if word {
        !after.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_')
    } else {
        // A sign right behind a documentation mark is part of the mark.
        after.is_empty() || after.starts_with(char::is_whitespace)
    };
    (fits && (word || spaced || !documented)).then_some(tag.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rust() -> CommentSyntax<'static> {
        CommentSyntax::from_openers(["//", "/*"])
    }

    fn hash() -> CommentSyntax<'static> {
        CommentSyntax::from_openers(["#"])
    }

    const TAGS: [&str; 9] = [
        "!",
        "IMPORTANT",
        "?",
        "TODO",
        "FIXME",
        "*",
        "//",
        "NOTE",
        "HACK",
    ];

    fn tag(text: &str, syntax: &CommentSyntax<'_>) -> Option<&'static str> {
        tag_at(text, syntax, &TAGS).map(|found| TAGS[found.tag])
    }

    #[test]
    fn a_comment_that_starts_with_a_word_is_tagged() {
        assert_eq!(tag("// TODO: later", &rust()), Some("TODO"));
        assert_eq!(tag("//TODO later", &rust()), Some("TODO"));
        assert_eq!(tag("# FIXME(jean) broken", &hash()), Some("FIXME"));
        assert_eq!(tag("/* HACK around it */", &rust()), Some("HACK"));
        assert_eq!(tag("  // NOTE", &rust()), Some("NOTE"));
        assert_eq!(tag("// IMPORTANT, read this", &rust()), Some("IMPORTANT"));
    }

    #[test]
    fn a_word_is_read_whole_and_in_capitals() {
        assert_eq!(tag("// TODOS are listed", &rust()), None);
        assert_eq!(tag("// TODO_LATER", &rust()), None);
        assert_eq!(tag("// todo: later", &rust()), None);
        assert_eq!(tag("// Note that", &rust()), None);
        assert_eq!(tag("// see the TODO list", &rust()), None);
    }

    #[test]
    fn a_sign_needs_a_space_after_it() {
        assert_eq!(tag("// ! stop", &rust()), Some("!"));
        assert_eq!(tag("// ? why", &rust()), Some("?"));
        assert_eq!(tag("// * remember", &rust()), Some("*"));
        assert_eq!(tag("//! stop", &rust()), None);
        assert_eq!(tag("//?", &rust()), Some("?"));
        assert_eq!(tag("// *.rs files", &rust()), None);
        assert_eq!(tag("# !important", &hash()), None);
        assert_eq!(tag("#!/usr/bin/env python", &hash()), None);
        assert_eq!(tag("# ? why", &hash()), Some("?"));
    }

    #[test]
    fn a_documentation_comment_is_no_tag_but_may_start_with_one() {
        assert_eq!(tag("/// ! careful", &rust()), Some("!"));
        assert_eq!(tag("/// TODO: document", &rust()), Some("TODO"));
        assert_eq!(tag("//! crate docs", &rust()), None);
        assert_eq!(tag("///! odd", &rust()), None);
        assert_eq!(tag("/** * item */", &rust()), Some("*"));
        assert_eq!(tag("/** text", &rust()), None);
        assert_eq!(tag("/*! text", &rust()), None);
    }

    #[test]
    fn commented_out_code_is_a_comment_opened_twice() {
        assert_eq!(tag("// // let x = 1;", &rust()), Some("//"));
        assert_eq!(tag("// /* old */", &rust()), None);
        assert_eq!(tag("# # run();", &hash()), Some("//"));
        // Three slashes are a documentation comment.
        assert_eq!(tag("/// text", &rust()), None);
        assert_eq!(tag("//// banner", &rust()), None);
        assert_eq!(tag("## heading", &hash()), None);
    }

    #[test]
    fn a_line_inside_a_block_comment_may_begin_with_its_star() {
        assert_eq!(tag(" * TODO: fix", &rust()), Some("TODO"));
        assert_eq!(tag("   * ! careful", &rust()), Some("!"));
        assert_eq!(tag(" * * point", &rust()), Some("*"));
        assert_eq!(tag(" * plain", &rust()), None);
        assert_eq!(tag(" */", &rust()), None);
        assert_eq!(tag("   FIXME later */", &rust()), Some("FIXME"));
    }

    #[test]
    fn the_earliest_tag_of_the_list_wins() {
        let tags = ["TODO", "TODO"];
        assert_eq!(tag_at("// TODO", &rust(), &tags).map(|t| t.tag), Some(0));
        assert_eq!(tag_at("// nothing", &rust(), &tags), None);
        assert_eq!(tag_at("// TODO", &rust(), &[] as &[&str]), None);
    }

    #[test]
    fn the_position_of_the_tag_is_reported() {
        let found = tag_at("  // TODO: x", &rust(), &TAGS).expect("tagged");
        assert_eq!(&"  // TODO: x"[found.start..found.end], "TODO");
        let found = tag_at("/// ! x", &rust(), &TAGS).expect("tagged");
        assert_eq!(&"/// ! x"[found.start..found.end], "!");
        let found = tag_at("# # x", &hash(), &TAGS).expect("tagged");
        assert_eq!(&"# # x"[found.start..found.end], "#");
    }

    #[test]
    fn a_line_of_code_is_searched_for_its_comment() {
        let find = |line: &str, syntax: &CommentSyntax<'_>| {
            find_in_line(line, syntax, &TAGS).map(|found| (TAGS[found.tag], found.start))
        };
        assert_eq!(
            find("let x = 1; // TODO: more", &rust()),
            Some(("TODO", 14))
        );
        assert_eq!(find("    // FIXME broken", &rust()), Some(("FIXME", 7)));
        assert_eq!(find("run() # NOTE fast", &hash()), Some(("NOTE", 8)));
        assert_eq!(find("TODO: buy milk", &rust()), None);
        assert_eq!(find("let TODO = 1;", &rust()), None);
        assert_eq!(find("x // see TODO", &rust()), None);
        // An opener inside a string is no comment.
        assert_eq!(find("let s = \"// TODO: not\";", &rust()), None);
        assert_eq!(find("let s = \"a \\\" // TODO\";", &rust()), None);
        assert_eq!(
            find("let s = \"x\"; // TODO: yes", &rust()),
            Some(("TODO", 16))
        );
        assert_eq!(find(" * TODO: block line", &rust()), Some(("TODO", 3)));
        assert_eq!(find("* TODO: a list item", &hash()), None);
        assert_eq!(
            find("url = \"http://x\"; // HACK", &rust()),
            Some(("HACK", 21))
        );
    }

    #[test]
    fn generic_syntax_knows_the_common_openers() {
        let syntax = CommentSyntax::generic();
        for text in [
            "// TODO",
            "# TODO",
            "-- TODO",
            "/* TODO",
            "; TODO",
            "<!-- TODO",
        ] {
            assert_eq!(tag(text, &syntax), Some("TODO"), "{text}");
        }
        assert_eq!(CommentSyntax::from_openers([]), CommentSyntax::generic());
    }

    #[test]
    fn the_longest_opener_wins() {
        let syntax = CommentSyntax::from_openers(["--", "--[["]);
        assert_eq!(tag("--[[ TODO", &syntax), Some("TODO"));
        assert_eq!(tag("-- TODO", &syntax), Some("TODO"));
    }

    #[test]
    fn a_language_gives_its_own_openers() {
        let registry = crate::LanguageRegistry::new();
        let python = registry.by_name("python").expect("bundled");
        assert_eq!(
            CommentSyntax::of(&python),
            CommentSyntax::from_openers(["#"])
        );
        let rust = registry.by_name("rust").expect("bundled");
        assert_eq!(
            CommentSyntax::of(&rust),
            CommentSyntax::from_openers(["//", "/*"])
        );
        // JSON has no comments; its syntax is the generic one.
        let json = registry.by_name("json").expect("bundled");
        assert_eq!(CommentSyntax::of(&json), CommentSyntax::generic());
    }
}
