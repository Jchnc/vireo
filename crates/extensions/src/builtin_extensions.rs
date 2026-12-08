//! The extensions that come with Vireo.
//!
//! What Vireo bundles (the languages it knows, its color themes and its icon themes) is shown and
//! managed as extensions, so that it is listed beside what is installed, can be switched off the
//! same way, and can be given way to by an installed extension. These are not folders on disk
//! and run no script: each is a row of static data that names what it holds, and the registries
//! of languages and themes do the work. Nothing here is read or parsed at startup.
//!
//! Every bundled language, color theme and icon theme belongs to exactly one of them; tests keep
//! that true as languages and themes are added.

use crate::preferences::Preferences;

/// An extension that is part of Vireo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinExtension {
    /// The id, which names it in the preferences that switch extensions off: `vireo.` and a
    /// word for what it holds.
    pub id: &'static str,
    /// The name shown in the list.
    pub name: &'static str,
    /// What it is for, in a sentence.
    pub description: &'static str,
    /// Whether it cannot be switched off. The default themes are: they are what Vireo falls
    /// back to when the chosen theme is gone, so something has to be there.
    pub always_on: bool,
    /// The languages it holds, by the name the language registry knows them by. Includes the
    /// ones that are only reachable through injection, such as Markdown's inline half.
    pub languages: &'static [&'static str],
    /// The color themes it holds, by name.
    pub themes: &'static [&'static str],
    /// The icon themes it holds, by name.
    pub icon_themes: &'static [&'static str],
}

impl BuiltinExtension {
    /// The version: Vireo's own, since they ship together.
    pub const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    /// Whether it is in effect, given what the user switched off.
    pub fn is_on(&self, preferences: &Preferences) -> bool {
        self.always_on || preferences.is_enabled(self.id)
    }

    /// The words a search looks in, lowercase: name, id and description, and the names of what it
    /// holds.
    pub fn search_text(&self) -> String {
        let held = self
            .languages
            .iter()
            .chain(self.themes)
            .chain(self.icon_themes)
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        format!("{} {} {} {held}", self.name, self.id, self.description).to_lowercase()
    }
}

const fn languages(
    id: &'static str,
    name: &'static str,
    description: &'static str,
    languages: &'static [&'static str],
) -> BuiltinExtension {
    BuiltinExtension {
        id,
        name,
        description,
        always_on: false,
        languages,
        themes: &[],
        icon_themes: &[],
    }
}

const fn themes(
    id: &'static str,
    name: &'static str,
    description: &'static str,
    always_on: bool,
    themes: &'static [&'static str],
) -> BuiltinExtension {
    BuiltinExtension {
        id,
        name,
        description,
        always_on,
        languages: &[],
        themes,
        icon_themes: &[],
    }
}

const fn icon_themes(
    id: &'static str,
    name: &'static str,
    description: &'static str,
    always_on: bool,
    icon_themes: &'static [&'static str],
) -> BuiltinExtension {
    BuiltinExtension {
        id,
        name,
        description,
        always_on,
        languages: &[],
        themes: &[],
        icon_themes,
    }
}

/// Every extension that comes with Vireo: the languages first, then the color themes and the
/// icon themes, each group by name.
pub const BUILTIN_EXTENSIONS: &[BuiltinExtension] = &[
    languages(
        "vireo.cpp",
        "C and C++",
        "Recognizes C and C++ files and colors them as their grammars read them.",
        &["C", "C++"],
    ),
    languages(
        "vireo.csharp",
        "C#",
        "Recognizes C# files and scripts and colors them as the C# grammar reads them, with an \
         outline of their namespaces, types and members.",
        &["C#"],
    ),
    languages(
        "vireo.config",
        "Configuration Files",
        "Recognizes .env, .ini, .properties, .gitignore, .gitattributes and CODEOWNERS files and \
         colors them.",
        &[
            "Properties",
            "INI",
            "Dotenv",
            "Ignore",
            "Git Attributes",
            "CODEOWNERS",
        ],
    ),
    languages(
        "vireo.dart",
        "Dart",
        "Recognizes Dart files and colors them as the Dart grammar reads them, with the code in \
         their strings, and an outline of their classes and functions.",
        &["Dart"],
    ),
    languages(
        "vireo.docker",
        "Dockerfile",
        "Recognizes Dockerfiles and Containerfiles and colors them.",
        &["Dockerfile"],
    ),
    languages(
        "vireo.go",
        "Go",
        "Recognizes Go files and colors them as the Go grammar reads them.",
        &["Go"],
    ),
    languages(
        "vireo.http",
        "HTTP",
        "Recognizes .http and .rest request files, colors them and colors the bodies of their \
         requests as the languages they are written in.",
        &["HTTP"],
    ),
    languages(
        "vireo.java",
        "Java and Kotlin",
        "Recognizes Java and Kotlin files and colors them as their grammars read them.",
        &["Java", "Kotlin"],
    ),
    languages(
        "vireo.javascript",
        "JavaScript and TypeScript",
        "Recognizes JavaScript, JSX, TypeScript and TSX files and colors them as their grammars \
         read them.",
        &["JavaScript", "TypeScript", "TSX"],
    ),
    languages(
        "vireo.json",
        "JSON",
        "Recognizes JSON and JSON with Comments files and colors them.",
        &["JSON", "JSONC"],
    ),
    languages(
        "vireo.lua",
        "Lua and Luau",
        "Recognizes Lua and Luau files and colors them as their grammars read them.",
        &["Lua", "Luau"],
    ),
    languages(
        "vireo.make",
        "Makefile",
        "Recognizes Makefiles and colors them.",
        &["Makefile"],
    ),
    languages(
        "vireo.markdown",
        "Markdown",
        "Recognizes Markdown files and colors them, with the code in their fences colored as \
         the languages it is written in.",
        &["Markdown", "Markdown Inline"],
    ),
    languages(
        "vireo.php",
        "PHP",
        "Recognizes PHP files and scripts and colors them, with the HTML around their tags and \
         the code in their heredocs colored as the languages they are written in.",
        &["PHP"],
    ),
    languages(
        "vireo.powershell",
        "PowerShell",
        "Recognizes PowerShell scripts, modules and manifests and colors them, with an outline of \
         their functions and classes.",
        &["PowerShell"],
    ),
    languages(
        "vireo.python",
        "Python",
        "Recognizes Python files and scripts and colors them as the Python grammar reads them.",
        &["Python"],
    ),
    languages(
        "vireo.ruby",
        "Ruby",
        "Recognizes Ruby files, Rakefiles and Gemfiles and colors them as the Ruby grammar reads \
         them, with indentation that follows their blocks.",
        &["Ruby"],
    ),
    languages(
        "vireo.rust",
        "Rust",
        "Recognizes Rust files and colors them as the Rust grammar reads them.",
        &["Rust"],
    ),
    languages(
        "vireo.shell",
        "Shell",
        "Recognizes Bash, Zsh and shell scripts and colors them as the Bash grammar reads them.",
        &["Bash"],
    ),
    languages(
        "vireo.sql",
        "SQL",
        "Recognizes SQL files and colors them, with an outline of the tables, views and functions \
         they create.",
        &["SQL"],
    ),
    languages(
        "vireo.swift",
        "Swift",
        "Recognizes Swift files and scripts and colors them as the Swift grammar reads them, with \
         an outline of their types and functions.",
        &["Swift"],
    ),
    languages(
        "vireo.toml",
        "TOML",
        "Recognizes TOML files, Cargo.lock among them, and colors them.",
        &["TOML"],
    ),
    languages(
        "vireo.components",
        "Vue and Svelte",
        "Recognizes Vue and Svelte components and colors their templates and blocks, with the \
         scripts and styles inside them colored as the languages they are written in.",
        &["Vue", "Svelte"],
    ),
    languages(
        "vireo.web",
        "HTML and CSS",
        "Recognizes HTML files and stylesheets in CSS, SCSS, Sass and Less, and colors them, \
         with the scripts and styles inside pages colored as the languages they are written in.",
        &["HTML", "CSS", "SCSS", "Sass", "Less"],
    ),
    languages(
        "vireo.xml",
        "XML",
        "Recognizes XML and the files that are written in it, such as project files, SVG and \
         property lists, and colors them.",
        &["XML"],
    ),
    languages(
        "vireo.yaml",
        "YAML",
        "Recognizes YAML files and colors them.",
        &["YAML"],
    ),
    themes(
        "vireo.catppuccin",
        "Catppuccin Themes",
        "Catppuccin Latte, Frappé, Macchiato and Mocha, in the colors of the \
         Catppuccin palette.",
        false,
        &[
            "Catppuccin Frappé",
            "Catppuccin Latte",
            "Catppuccin Macchiato",
            "Catppuccin Mocha",
        ],
    ),
    themes(
        "vireo.dracula",
        "Dracula Theme",
        "Dracula, in the colors of the Dracula specification.",
        false,
        &["Dracula"],
    ),
    themes(
        "vireo.github-theme",
        "GitHub Themes",
        "GitHub Light and GitHub Dark, in the colors of GitHub's interface and code view.",
        false,
        &["GitHub Dark", "GitHub Light"],
    ),
    themes(
        "vireo.high-contrast",
        "High Contrast Themes",
        "High Contrast Dark and High Contrast Light, with text, code and the terminal \
         at 7:1 or more against the editor, a border on every surface and a focus ring \
         that stands out from it, for reading in poor light or with low vision.",
        false,
        &["High Contrast Dark", "High Contrast Light"],
    ),
    themes(
        "vireo.one",
        "One Themes",
        "One Dark and One Light, in the colors of Atom's One themes.",
        false,
        &["One Dark", "One Light"],
    ),
    themes(
        "vireo.themes",
        "Vireo Themes",
        "Vireo Dark and Vireo Light, the colors Vireo comes with. They are what Vireo shows for \
         the dark and the light appearance of the system until another theme is chosen, so \
         they are always on.",
        true,
        &["Vireo Dark", "Vireo Light"],
    ),
    icon_themes(
        "vireo.file-icons",
        "Vireo File Icons",
        "The file and folder icons Vireo comes with, drawn in the colors of the color theme. \
         They are what Vireo falls back to, so they are always on.",
        true,
        &["Vireo"],
    ),
    icon_themes(
        "vireo.file-icons-minimal",
        "Vireo Minimal File Icons",
        "A restrained set of file and folder icons, drawn in the muted color of the interface.",
        false,
        &["Vireo Minimal"],
    ),
    icon_themes(
        "vireo.file-icons-vivid",
        "Vireo Vivid File Icons",
        "File and folder icons with a motif in each page for the kind of file, drawn in the \
         colors of the color theme.",
        false,
        &["Vireo Vivid"],
    ),
];

/// The extension that comes with Vireo and has this id.
pub fn builtin_extension(id: &str) -> Option<&'static BuiltinExtension> {
    BUILTIN_EXTENSIONS
        .iter()
        .find(|extension| extension.id == id)
}

/// The extension that comes with Vireo and holds the language `name`, ignoring case.
pub fn builtin_of_language(name: &str) -> Option<&'static BuiltinExtension> {
    BUILTIN_EXTENSIONS.iter().find(|extension| {
        extension
            .languages
            .iter()
            .any(|held| held.eq_ignore_ascii_case(name))
    })
}

/// What the extensions that come with Vireo hold that is switched off, by name, as the registries
/// are told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwitchedOff {
    /// The names of languages.
    pub languages: Vec<&'static str>,
    /// The names of color themes.
    pub themes: Vec<&'static str>,
    /// The names of icon themes.
    pub icon_themes: Vec<&'static str>,
}

impl SwitchedOff {
    /// What the preferences switch off. An extension that cannot be switched off is never in it,
    /// whatever the file says.
    pub fn of(preferences: &Preferences) -> Self {
        let mut off = Self::default();
        for extension in BUILTIN_EXTENSIONS
            .iter()
            .filter(|extension| !extension.is_on(preferences))
        {
            off.languages.extend(extension.languages);
            off.themes.extend(extension.themes);
            off.icon_themes.extend(extension.icon_themes);
        }
        off
    }

    /// Whether nothing is switched off.
    pub fn is_empty(&self) -> bool {
        self.languages.is_empty() && self.themes.is_empty() && self.icon_themes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use vireo_theme::{IconThemeRegistry, ThemeRegistry};

    use super::*;

    /// Where each name is held, which must be in one place only.
    fn holders<'a>(
        names_of: impl Fn(&'a BuiltinExtension) -> &'a [&'static str],
    ) -> BTreeMap<&'static str, Vec<&'static str>> {
        let mut found: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for extension in BUILTIN_EXTENSIONS {
            for name in names_of(extension) {
                found.entry(name).or_default().push(extension.id);
            }
        }
        found
    }

    fn assert_each_held_once(
        what: &str,
        bundled: &BTreeSet<String>,
        held: &BTreeMap<&'static str, Vec<&'static str>>,
    ) {
        for (name, owners) in held {
            assert_eq!(owners.len(), 1, "{what} {name} is held by {owners:?}");
        }
        let held_names: BTreeSet<String> = held.keys().map(|name| (*name).to_owned()).collect();
        let orphans: Vec<_> = bundled.difference(&held_names).collect();
        let ghosts: Vec<_> = held_names.difference(bundled).collect();
        assert!(
            orphans.is_empty() && ghosts.is_empty(),
            "{what}: held by no extension {orphans:?}, held but not bundled {ghosts:?}"
        );
    }

    #[test]
    fn every_bundled_language_is_held_by_exactly_one_extension() {
        let bundled = vireo_language::bundled_specs()
            .into_iter()
            .map(|spec| spec.name.into_owned())
            .collect();
        assert_each_held_once(
            "language",
            &bundled,
            &holders(|extension| extension.languages),
        );
    }

    #[test]
    fn every_bundled_theme_is_held_by_exactly_one_extension() {
        let bundled = ThemeRegistry::with_builtins()
            .names()
            .map(str::to_owned)
            .collect();
        assert_each_held_once("theme", &bundled, &holders(|extension| extension.themes));
    }

    #[test]
    fn every_bundled_icon_theme_is_held_by_exactly_one_extension() {
        let bundled = IconThemeRegistry::with_builtins()
            .names()
            .map(str::to_owned)
            .collect();
        assert_each_held_once(
            "icon theme",
            &bundled,
            &holders(|extension| extension.icon_themes),
        );
    }

    #[test]
    fn ids_are_unique_and_follow_the_shape_of_extension_ids() {
        let mut seen = BTreeSet::new();
        for extension in BUILTIN_EXTENSIONS {
            assert!(
                seen.insert(extension.id),
                "{} is listed twice",
                extension.id
            );
            let word = extension
                .id
                .strip_prefix("vireo.")
                .expect("starts with vireo.");
            assert!(
                !word.is_empty()
                    && word
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
                "{}",
                extension.id
            );
            assert!(!extension.name.is_empty() && !extension.description.is_empty());
            assert!(
                !(extension.languages.is_empty()
                    && extension.themes.is_empty()
                    && extension.icon_themes.is_empty()),
                "{} holds nothing",
                extension.id
            );
        }
    }

    #[test]
    fn the_defaults_the_registries_fall_back_to_cannot_be_switched_off() {
        let themes = ThemeRegistry::with_builtins();
        for appearance in [
            vireo_theme::Appearance::Dark,
            vireo_theme::Appearance::Light,
        ] {
            let default = &themes.default_for(appearance).name;
            let owner = BUILTIN_EXTENSIONS
                .iter()
                .find(|extension| extension.themes.contains(&default.as_str()))
                .expect("held");
            assert!(
                owner.always_on,
                "{default} is switched off with {}",
                owner.id
            );
        }
        let icons = BUILTIN_EXTENSIONS
            .iter()
            .find(|extension| extension.icon_themes.contains(&IconThemeRegistry::DEFAULT))
            .expect("held");
        assert!(icons.always_on);
    }

    #[test]
    fn what_the_preferences_switch_off_is_what_the_registries_are_told() {
        let mut preferences = Preferences::default();
        assert!(SwitchedOff::of(&preferences).is_empty());
        preferences.set_enabled("vireo.java", false);
        preferences.set_enabled("vireo.github-theme", false);
        preferences.set_enabled("vireo.file-icons-vivid", false);
        let off = SwitchedOff::of(&preferences);
        assert_eq!(off.languages, ["Java", "Kotlin"]);
        assert_eq!(off.themes, ["GitHub Dark", "GitHub Light"]);
        assert_eq!(off.icon_themes, ["Vireo Vivid"]);
    }

    #[test]
    fn what_is_switched_off_is_kept_with_the_choices_about_installed_extensions() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(crate::PREFERENCES_FILE);
        let mut preferences = Preferences::default();
        preferences.set_enabled("vireo.cobol", false);
        preferences.set_enabled("vireo.python", false);
        preferences.set_enabled("acme.words", false);
        preferences.save(&path).expect("saves");

        let text = std::fs::read_to_string(&path).expect("reads");
        assert!(text.contains("\"disabled\""), "{text}");
        let loaded = Preferences::load(&path);
        assert!(!loaded.is_enabled("acme.words"));
        // The same list holds both, and ids that name nothing do no harm.
        assert_eq!(SwitchedOff::of(&loaded).languages, ["Python"]);
        assert!(
            !builtin_extension("vireo.python")
                .expect("exists")
                .is_on(&loaded)
        );
        assert!(
            builtin_extension("vireo.rust")
                .expect("exists")
                .is_on(&loaded)
        );
    }

    #[test]
    fn an_extension_that_is_always_on_stays_on_whatever_the_file_says() {
        let mut preferences = Preferences::default();
        preferences.set_enabled("vireo.themes", false);
        preferences.set_enabled("vireo.file-icons", false);
        assert!(SwitchedOff::of(&preferences).is_empty());
        assert!(
            builtin_extension("vireo.themes")
                .expect("exists")
                .is_on(&preferences)
        );
    }

    #[test]
    fn a_language_is_found_by_its_name_whatever_the_case() {
        assert_eq!(
            builtin_of_language("rust").map(|e| e.id),
            Some("vireo.rust")
        );
        assert_eq!(builtin_of_language("C++").map(|e| e.id), Some("vireo.cpp"));
        assert_eq!(
            builtin_of_language("markdown inline").map(|e| e.id),
            Some("vireo.markdown")
        );
        assert!(builtin_of_language("COBOL").is_none());
        assert!(builtin_extension("vireo.nothing").is_none());
    }
}
