//! The extensions that come with Vireo, as the interface lists them: the row each has in the
//! Extensions view and the page that says what it holds and whether an installed extension
//! has taken something of it over.
//!
//! They are not folders. [`vireo_extensions::BUILTIN_EXTENSIONS`] names what each holds, the
//! registries of languages and themes know the rest, and a page is worked out from the two when
//! it is opened.

use vireo_extensions::{BuiltinExtension, Extension, builtin_extension};
use vireo_language::{BundledEffect, LanguageSpec};

use super::Item;
use super::catalog::{Origin, State};
use super::details::Group;

/// What names a built-in extension in events: its id behind this, so that it cannot be taken
/// for a folder.
pub(crate) const PREFIX: &str = "builtin:";

/// How many files of a language a line names before it says how many more there are.
const FILES_SHOWN: usize = 8;

/// The key of the built-in extension `id`.
pub(crate) fn key_of(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// The built-in extension a key names.
pub(crate) fn extension_of(key: &str) -> Option<&'static BuiltinExtension> {
    builtin_extension(key.strip_prefix(PREFIX)?)
}

/// What an installed extension does to a language Vireo has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Override {
    /// The name of the extension that does it.
    pub by: String,
    /// The language of Vireo it is done to.
    pub language: String,
    /// Whether its grammar and queries take the place of Vireo's, or it only adds to them.
    pub replaces: bool,
}

/// What the extensions that are switched on do to the languages of Vireo.
pub(crate) fn overrides(list: &[Extension]) -> Vec<Override> {
    list.iter()
        .flat_map(|extension| {
            extension.manifest.languages.iter().filter_map(|language| {
                let BundledEffect { language, replaces } =
                    vireo_language::bundled_effect(&language.spec(&extension.dir))?;
                Some(Override {
                    by: extension.manifest.name.clone(),
                    language,
                    replaces,
                })
            })
        })
        .collect()
}

/// The part of `overrides` that is about the languages of `extension`.
fn affecting<'a>(
    extension: &'a BuiltinExtension,
    overrides: &'a [Override],
) -> impl Iterator<Item = &'a Override> {
    overrides.iter().filter(|done| {
        extension
            .languages
            .iter()
            .any(|held| held.eq_ignore_ascii_case(&done.language))
    })
}

/// The row of a built-in extension.
pub(crate) fn item(extension: &BuiltinExtension, enabled: bool, overrides: &[Override]) -> Item {
    let note = enabled.then(|| note(extension, overrides)).flatten();
    let search = format!(
        "{} built-in builtin {}",
        extension.search_text(),
        note.as_deref().unwrap_or_default().to_lowercase()
    );
    Item {
        key: key_of(extension.id),
        id: extension.id.to_owned(),
        name: extension.name.to_owned(),
        version: Some(BuiltinExtension::VERSION.to_owned()),
        description: Some(extension.description.to_owned()),
        origin: Origin::Builtin,
        state: if enabled {
            State::Active
        } else {
            State::Disabled
        },
        enabled,
        dir: std::path::PathBuf::new(),
        locked: extension.always_on,
        note,
        loaded: true,
        search,
    }
}

/// The one line a row says about an extension that something took over: who replaced what.
fn note(extension: &BuiltinExtension, overrides: &[Override]) -> Option<String> {
    let done: Vec<&Override> = affecting(extension, overrides).collect();
    let (replaced, extended): (Vec<&Override>, Vec<&Override>) =
        done.into_iter().partition(|done| done.replaces);
    let names = |list: &[&Override]| {
        let mut names: Vec<&str> = list.iter().map(|done| done.by.as_str()).collect();
        names.dedup();
        names.join(", ")
    };
    match (replaced.is_empty(), extended.is_empty()) {
        (true, true) => None,
        (false, _) => Some(format!("Replaced by {}", names(&replaced))),
        (true, false) => Some(format!("Extended by {}", names(&extended))),
    }
}

/// What the page lists besides the README: what the extension holds, kind by kind, and, for
/// languages, which extension is the one in use.
pub(crate) fn groups(
    extension: &BuiltinExtension,
    enabled: bool,
    overrides: &[Override],
) -> Vec<Group> {
    // What is switched off is in use by no one, and nothing took it over.
    let overrides = if enabled { overrides } else { &[] };
    let mut groups = Vec::new();
    let mut add = |title: &'static str, lines: Vec<String>| {
        if !lines.is_empty() {
            groups.push(Group { title, lines });
        }
    };
    let specs: Vec<LanguageSpec> = vireo_language::bundled_specs()
        .into_iter()
        .filter(|spec| {
            extension
                .languages
                .iter()
                .any(|held| held.eq_ignore_ascii_case(&spec.name))
        })
        .collect();
    add("Languages", specs.iter().map(language_line).collect());
    add(
        "Names in code fences",
        specs
            .iter()
            .filter(|spec| !spec.aliases.is_empty())
            .map(|spec| {
                let aliases: Vec<&str> = spec.aliases.iter().map(AsRef::as_ref).collect();
                format!("{}: {}", spec.name, aliases.join(", "))
            })
            .collect(),
    );
    add(
        "Grammars",
        specs
            .iter()
            .filter(|spec| spec.grammar.is_some())
            .map(|spec| {
                let replaced = overrides
                    .iter()
                    .find(|done| done.replaces && done.language.eq_ignore_ascii_case(&spec.name));
                match replaced {
                    Some(done) => format!("{}: tree-sitter, replaced by {}", spec.name, done.by),
                    None => format!("{}: tree-sitter, built in", spec.name),
                }
            })
            .collect(),
    );
    add(
        "Queries",
        specs
            .iter()
            .filter_map(|spec| {
                let kinds: Vec<&str> = [
                    (!spec.queries.highlights.is_empty(), "colors"),
                    (!spec.queries.injections.is_empty(), "injections"),
                    (!spec.queries.folds.is_empty(), "folds"),
                    (!spec.queries.indents.is_empty(), "indents"),
                    (!spec.queries.outline.is_empty(), "outline"),
                ]
                .into_iter()
                .filter_map(|(has, kind)| has.then_some(kind))
                .collect();
                (!kinds.is_empty()).then(|| format!("{}: {}", spec.name, kinds.join(", ")))
            })
            .collect(),
    );
    add("Language servers", servers(&specs));
    add("Color themes", color_themes(extension));
    add(
        "Icon themes",
        extension
            .icon_themes
            .iter()
            .map(|name| (*name).to_owned())
            .collect(),
    );
    if !extension.languages.is_empty() {
        add(
            "In use",
            if enabled {
                in_use(extension, overrides)
            } else {
                vec!["Nothing: it is switched off.".to_owned()]
            },
        );
    }
    groups
}

/// A language in a line: its name and the files it takes.
fn language_line(spec: &LanguageSpec) -> String {
    if spec.hidden {
        return format!("{}: inside other languages only", spec.name);
    }
    let files: Vec<String> = spec
        .extensions
        .iter()
        .map(|extension| format!(".{extension}"))
        .chain(spec.file_names.iter().map(ToString::to_string))
        .collect();
    if files.is_empty() {
        return spec.name.to_string();
    }
    let more = files.len().saturating_sub(FILES_SHOWN);
    let shown = files[..files.len() - more].join(", ");
    match more {
        0 => format!("{}: {shown}", spec.name),
        more => format!("{}: {shown} and {more} more", spec.name),
    }
}

/// The language servers Vireo starts for the languages, as `server, other for Language`.
fn servers(specs: &[LanguageSpec]) -> Vec<String> {
    let registry = vireo_lsp::ServerRegistry::builtin();
    specs
        .iter()
        .filter_map(|spec| {
            let names: Vec<&str> = registry
                .candidates(&spec.name)
                .iter()
                .map(|server| server.name.as_str())
                .collect();
            (!names.is_empty()).then(|| format!("{} for {}", names.join(", "), spec.name))
        })
        .collect()
}

/// The color themes of the extension, each with whether it is dark or light.
fn color_themes(extension: &BuiltinExtension) -> Vec<String> {
    if extension.themes.is_empty() {
        return Vec::new();
    }
    let registry = vireo_theme::ThemeRegistry::with_builtins();
    extension
        .themes
        .iter()
        .map(
            |name| match registry.get(name).map(|theme| theme.appearance) {
                Some(vireo_theme::Appearance::Dark) => format!("{name} (dark)"),
                Some(vireo_theme::Appearance::Light) => format!("{name} (light)"),
                None => (*name).to_owned(),
            },
        )
        .collect()
}

/// Which extension answers for each language: this one, unless an installed extension replaced
/// its grammar and queries or added to them.
fn in_use(extension: &BuiltinExtension, overrides: &[Override]) -> Vec<String> {
    let done: Vec<&Override> = affecting(extension, overrides).collect();
    if done.is_empty() {
        return vec!["Everything here is provided by this extension.".to_owned()];
    }
    done.into_iter()
        .map(|done| {
            if done.replaces {
                format!(
                    "{}: the grammar and queries of {} are used, not these",
                    done.language, done.by
                )
            } else {
                format!("{}: these, with what {} adds", done.language, done.by)
            }
        })
        .collect()
}

/// The text of the page, in Markdown: what the extension is and what switching it off does.
pub(crate) fn readme(extension: &BuiltinExtension) -> String {
    let mut text = format!(
        "{}\n\nIt comes with Vireo: it needs no installation, asks for no permissions and runs no \
         script, and its version is Vireo's.\n",
        extension.description
    );
    if extension.always_on {
        text.push_str(
            "\n## Always on\n\nVireo falls back to this when what is chosen is gone, so it \
             cannot be switched off.\n",
        );
        return text;
    }
    text.push_str("\n## Switching it off\n\n");
    if !extension.languages.is_empty() {
        text.push_str(
            "Files of its languages open as plain text, with no colors, no folding, no outline \
             and no language server, unless another extension provides the language. Open \
             files take the change at once.\n",
        );
    } else if !extension.themes.is_empty() {
        text.push_str(
            "Its themes leave the list of color themes. If one of them is showing, Vireo shows \
             the default theme for the appearance of the system instead and says so.\n",
        );
    } else {
        text.push_str(
            "Its icon themes leave the list of file icon themes. If one of them is showing, \
             Vireo shows its default icons instead.\n",
        );
    }
    if !extension.languages.is_empty() {
        text.push_str(
            "\n## Replacing it\n\nAn installed extension that contributes a language of the \
             same name wins over this one. With a grammar of its own it replaces the grammar and \
             the queries; without one it adds file names, extensions and queries to these. The \
             list on this page says which of the two is in use.\n",
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(id: &str) -> &'static BuiltinExtension {
        builtin_extension(id).expect("exists")
    }

    fn replaced(by: &str, language: &str) -> Override {
        Override {
            by: by.to_owned(),
            language: language.to_owned(),
            replaces: true,
        }
    }

    #[test]
    fn a_key_names_the_extension_it_was_made_from() {
        assert_eq!(key_of("vireo.rust"), "builtin:vireo.rust");
        assert_eq!(
            extension_of("builtin:vireo.rust").map(|e| e.id),
            Some("vireo.rust")
        );
        assert!(extension_of("builtin:vireo.nothing").is_none());
        assert!(extension_of("C:/extensions/rust").is_none());
    }

    #[test]
    fn a_row_says_who_took_a_language_over() {
        let none = item(found("vireo.rust"), true, &[]);
        assert_eq!(none.note, None);
        assert_eq!(none.state, State::Active);
        assert_eq!(none.origin, Origin::Builtin);

        let over = [replaced("Acme Rust", "rust")];
        let row = item(found("vireo.rust"), true, &over);
        assert_eq!(row.note.as_deref(), Some("Replaced by Acme Rust"));
        // What does not hold the language is not touched.
        assert_eq!(item(found("vireo.python"), true, &over).note, None);
        // A switched-off extension has nothing to say about what took it over.
        assert_eq!(item(found("vireo.rust"), false, &over).note, None);
        assert_eq!(
            item(found("vireo.rust"), false, &over).state,
            State::Disabled
        );

        let added = [Override {
            replaces: false,
            ..replaced("Acme Make", "Makefile")
        }];
        assert_eq!(
            item(found("vireo.make"), true, &added).note.as_deref(),
            Some("Extended by Acme Make")
        );
    }

    #[test]
    fn a_row_is_found_by_what_it_holds_and_by_the_word_built_in() {
        let row = item(found("vireo.java"), true, &[]);
        for query in ["kotlin", "built-in", "java and"] {
            assert!(row.matches(query), "{query}");
        }
        assert!(!row.matches("python"));
        assert!(item(found("vireo.github-theme"), true, &[]).matches("github dark"));
    }

    #[test]
    fn the_page_lists_languages_with_their_files_and_servers() {
        let groups = groups(found("vireo.rust"), true, &[]);
        let lines = |title: &str| {
            groups
                .iter()
                .find(|group| group.title == title)
                .unwrap_or_else(|| panic!("no group {title}"))
                .lines
                .clone()
        };
        assert_eq!(lines("Languages"), ["Rust: .rs"]);
        assert_eq!(lines("Names in code fences"), ["Rust: rs"]);
        assert_eq!(lines("Grammars"), ["Rust: tree-sitter, built in"]);
        assert_eq!(lines("Queries"), ["Rust: colors, outline"]);
        assert_eq!(lines("Language servers"), ["rust-analyzer for Rust"]);
        assert_eq!(
            lines("In use"),
            ["Everything here is provided by this extension."]
        );
    }

    #[test]
    fn the_page_says_which_extension_is_in_use() {
        let replacing = groups(found("vireo.rust"), true, &[replaced("Acme Rust", "Rust")]);
        let grammars = replacing
            .iter()
            .find(|g| g.title == "Grammars")
            .expect("group");
        assert_eq!(grammars.lines, ["Rust: tree-sitter, replaced by Acme Rust"]);
        let in_use = replacing
            .iter()
            .find(|g| g.title == "In use")
            .expect("group");
        assert_eq!(
            in_use.lines,
            ["Rust: the grammar and queries of Acme Rust are used, not these"]
        );
        let adding = groups(
            found("vireo.make"),
            true,
            &[Override {
                replaces: false,
                ..replaced("Acme Make", "Makefile")
            }],
        );
        let in_use = adding.iter().find(|g| g.title == "In use").expect("group");
        assert_eq!(in_use.lines, ["Makefile: these, with what Acme Make adds"]);
    }

    #[test]
    fn a_switched_off_extension_says_it_is_in_use_by_no_one() {
        let over = [replaced("Acme Rust", "Rust")];
        let groups = groups(found("vireo.rust"), false, &over);
        let in_use = groups.iter().find(|g| g.title == "In use").expect("group");
        assert_eq!(in_use.lines, ["Nothing: it is switched off."]);
        let grammars = groups
            .iter()
            .find(|g| g.title == "Grammars")
            .expect("group");
        assert_eq!(grammars.lines, ["Rust: tree-sitter, built in"]);
    }

    #[test]
    fn themes_are_listed_with_their_appearance() {
        let groups = groups(found("vireo.github-theme"), true, &[]);
        let themes = groups
            .iter()
            .find(|g| g.title == "Color themes")
            .expect("group");
        assert_eq!(themes.lines, ["GitHub Dark (dark)", "GitHub Light (light)"]);
        assert!(groups.iter().all(|group| group.title != "In use"));
    }

    #[test]
    fn long_lists_of_files_are_cut_short() {
        let groups = groups(found("vireo.xml"), true, &[]);
        let line = &groups
            .iter()
            .find(|g| g.title == "Languages")
            .expect("group")
            .lines[0];
        assert!(line.starts_with("XML: .xml, .csproj"), "{line}");
        assert!(line.contains(" and ") && line.ends_with(" more"), "{line}");
    }

    #[test]
    fn every_language_server_vireo_knows_is_listed_under_a_bundled_language() {
        let held: Vec<String> = vireo_language::bundled_specs()
            .into_iter()
            .map(|spec| spec.name.into_owned())
            .collect();
        for entry in vireo_lsp::ServerRegistry::builtin().entries() {
            assert!(
                held.contains(&entry.language),
                "{} has a server but is not a bundled language",
                entry.language
            );
        }
    }

    #[test]
    fn the_readme_tells_what_switching_it_off_does() {
        let language = readme(found("vireo.go"));
        assert!(language.contains("plain text") && language.contains("Replacing it"));
        let theme = readme(found("vireo.github-theme"));
        assert!(theme.contains("default theme for the appearance"));
        assert!(!theme.contains("Replacing it"));
        let icons = readme(found("vireo.file-icons-vivid"));
        assert!(icons.contains("default icons"));
        assert!(readme(found("vireo.themes")).contains("Always on"));
    }
}
