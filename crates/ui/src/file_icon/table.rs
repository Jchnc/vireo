//! Which icon each extension and well-known name gets.
//!
//! The tables are written as groups that share an icon, which reads better
//! than a flat list, and are turned into hash maps once.

use std::collections::HashMap;
use std::sync::LazyLock;

use gpui_kit::assets::IconName as Lucide;

use super::{FileIcon, Tone, with_lowercase};

/// Source code: the file silhouette with angle brackets, in the hue of the
/// language.
const fn code(tone: Tone) -> FileIcon {
    FileIcon::new(Lucide::FileCode, tone)
}

/// Structured data written as braces.
const DATA: FileIcon = FileIcon::new(Lucide::FileBraces, Tone::Yellow);

/// Settings of a tool or a project.
const fn config(tone: Tone) -> FileIcon {
    FileIcon::new(Lucide::FileCog, tone)
}

/// Prose that has a hue, such as Markdown.
const DOCUMENT: FileIcon = FileIcon::new(Lucide::FileText, Tone::Teal);

/// A shell script.
const fn script(tone: Tone) -> FileIcon {
    FileIcon::new(Lucide::FileTerminal, tone)
}

/// The manifest of a package, a crate or a build.
const fn manifest(tone: Tone) -> FileIcon {
    FileIcon::new(Lucide::Package, tone)
}

/// A file a tool writes and nobody edits.
const LOCK: FileIcon = FileIcon::plain(Lucide::FileLock);

/// Environment variables, which may hold secrets.
const ENV: FileIcon = FileIcon::new(Lucide::FileKey, Tone::Green);

/// The patterns a tool leaves out, other than Git's own.
const IGNORE: FileIcon = FileIcon::plain(Lucide::Ban);

/// The version of a runtime a project pins.
const VERSION: FileIcon = FileIcon::new(Lucide::FileCog, Tone::Green);

/// Extensions that share an icon. Written lowercase.
const EXTENSIONS: &[(&[&str], FileIcon)] = &[
    (&["rs"], code(Tone::Orange)),
    (&["ts", "mts", "cts"], code(Tone::Blue)),
    (&["tsx", "jsx"], code(Tone::Cyan)),
    (&["js", "mjs", "cjs"], code(Tone::Yellow)),
    (&["py", "pyi", "pyw", "pyx", "ipynb"], code(Tone::Green)),
    (&["go"], code(Tone::Teal)),
    (
        &["c", "h", "cc", "cpp", "cxx", "hh", "hpp", "hxx", "ino"],
        code(Tone::Blue),
    ),
    (&["cs", "csx", "kt", "kts", "php"], code(Tone::Violet)),
    (
        &["java", "rb", "erb", "rake", "gemspec", "scala"],
        code(Tone::Red),
    ),
    (
        &["swift", "zig", "html", "htm", "xhtml", "xml", "svelte"],
        code(Tone::Orange),
    ),
    (&["vue", "lua", "clj"], code(Tone::Green)),
    (&["dart", "hs", "ex", "exs", "r"], code(Tone::Cyan)),
    (&["css"], code(Tone::Blue)),
    (&["scss", "sass", "less"], code(Tone::Pink)),
    (
        &[
            "json", "jsonc", "json5", "jsonl", "ndjson", "geojson", "ron",
        ],
        DATA,
    ),
    (
        &["toml", "ini", "cfg", "conf", "properties"],
        config(Tone::Teal),
    ),
    (&["yaml", "yml"], config(Tone::Pink)),
    (&["md", "markdown", "mdx", "rst", "adoc"], DOCUMENT),
    (&["txt", "text", "log"], FileIcon::plain(Lucide::FileText)),
    (&["pdf"], FileIcon::new(Lucide::FileText, Tone::Red)),
    (
        &["sql", "sqlite", "sqlite3", "db", "psql"],
        FileIcon::new(Lucide::Database, Tone::Cyan),
    ),
    (
        &["sh", "bash", "zsh", "fish", "ksh", "bat", "cmd"],
        script(Tone::Green),
    ),
    (&["ps1", "psm1", "psd1"], script(Tone::Blue)),
    (
        &[
            "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif", "tif", "tiff", "heic", "svg",
        ],
        FileIcon::new(Lucide::FileImage, Tone::Pink),
    ),
    (
        &[
            "zip", "tar", "gz", "tgz", "bz2", "xz", "zst", "7z", "rar", "jar",
        ],
        FileIcon::new(Lucide::FileArchive, Tone::Yellow),
    ),
    (
        &["ttf", "otf", "woff", "woff2", "eot"],
        FileIcon::plain(Lucide::FileType),
    ),
    (
        &["mp3", "wav", "flac", "ogg", "m4a", "aac"],
        FileIcon::new(Lucide::FileMusic, Tone::Violet),
    ),
    (
        &["mp4", "mov", "mkv", "webm", "avi"],
        FileIcon::new(Lucide::FileVideoCamera, Tone::Violet),
    ),
    (
        &["csv", "tsv", "xls", "xlsx"],
        FileIcon::new(Lucide::FileSpreadsheet, Tone::Green),
    ),
    (&["lock"], LOCK),
    (&["env"], ENV),
    (&["mk", "mak"], FileIcon::plain(Lucide::Hammer)),
    (
        &["dockerfile"],
        FileIcon::new(Lucide::Container, Tone::Cyan),
    ),
];

/// Whole file names that have an icon of their own. Written lowercase.
const NAMES: &[(&[&str], FileIcon)] = &[
    (&["cargo.toml"], manifest(Tone::Orange)),
    (
        &[
            "package.json",
            "gemfile",
            "pom.xml",
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
        ],
        manifest(Tone::Red),
    ),
    (
        &["pyproject.toml", "requirements.txt", "pipfile"],
        manifest(Tone::Green),
    ),
    (&["go.mod"], manifest(Tone::Teal)),
    (&["composer.json"], manifest(Tone::Violet)),
    (
        &[
            "package-lock.json",
            "go.sum",
            "pnpm-lock.yaml",
            "bun.lockb",
            "npm-shrinkwrap.json",
        ],
        LOCK,
    ),
    (
        &["tsconfig.json", "jsconfig.json", "tsconfig.base.json"],
        config(Tone::Blue),
    ),
    (
        &[
            ".editorconfig",
            ".prettierrc",
            ".eslintrc",
            ".babelrc",
            ".npmrc",
            ".gitconfig",
            ".rustfmt.toml",
            ".yarnrc",
            ".pnpmrc",
            ".pylintrc",
            ".flake8",
            ".swcrc",
            ".jshintrc",
            ".stylelintrc",
        ],
        config(Tone::Teal),
    ),
    (
        &[
            ".nvmrc",
            ".node-version",
            ".python-version",
            ".ruby-version",
            ".tool-versions",
        ],
        VERSION,
    ),
    (&["procfile"], script(Tone::Violet)),
    (&["codeowners"], FileIcon::plain(Lucide::Users)),
    (
        &[
            ".prettierignore",
            ".eslintignore",
            ".stylelintignore",
            ".npmignore",
            ".vscodeignore",
            ".gcloudignore",
            ".helmignore",
            ".ignore",
            ".hgignore",
        ],
        IGNORE,
    ),
    (
        &[".bashrc", ".zshrc", ".profile", ".bash_profile"],
        script(Tone::Green),
    ),
    (
        &[
            ".gitignore",
            ".gitattributes",
            ".gitmodules",
            ".gitkeep",
            ".mailmap",
        ],
        FileIcon::plain(Lucide::GitBranch),
    ),
    (
        &[
            "makefile",
            "gnumakefile",
            "justfile",
            "cmakelists.txt",
            "build.ninja",
        ],
        FileIcon::plain(Lucide::Hammer),
    ),
    (
        &[
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yml",
            "compose.yaml",
            ".dockerignore",
        ],
        FileIcon::new(Lucide::Container, Tone::Cyan),
    ),
];

/// What may follow the stem of a name that a [`Rule`] matches.
#[derive(Clone, Copy)]
enum Rest {
    /// Nothing, or the extension of a document.
    Document,
    /// Nothing, or anything after a dot.
    Dotted,
    /// Nothing, or anything after a dot, a dash or an underscore, as in
    /// `LICENSE-MIT`.
    Variant,
}

impl Rest {
    fn accepts(self, rest: &str) -> bool {
        match self {
            Self::Document => {
                rest.is_empty()
                    || rest
                        .strip_prefix('.')
                        .is_some_and(|extension| DOCUMENT_EXTENSIONS.contains(&extension))
            }
            Self::Dotted => rest.is_empty() || rest.starts_with('.'),
            Self::Variant => rest.is_empty() || rest.starts_with(['.', '-', '_']),
        }
    }
}

/// A family of names that begin alike, such as `.env` and `.env.local`.
struct Rule {
    stem: &'static str,
    rest: Rest,
    icon: FileIcon,
}

/// The extensions a `README` may have.
const DOCUMENT_EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "txt", "rst", "adoc"];

const RULES: &[Rule] = &[
    Rule {
        stem: "readme",
        rest: Rest::Document,
        icon: FileIcon::new(Lucide::BookOpen, Tone::Teal),
    },
    Rule {
        stem: "license",
        rest: Rest::Variant,
        icon: FileIcon::plain(Lucide::Scale),
    },
    Rule {
        stem: "licence",
        rest: Rest::Variant,
        icon: FileIcon::plain(Lucide::Scale),
    },
    Rule {
        stem: "copying",
        rest: Rest::Variant,
        icon: FileIcon::plain(Lucide::Scale),
    },
    Rule {
        stem: "dockerfile",
        rest: Rest::Dotted,
        icon: FileIcon::new(Lucide::Container, Tone::Cyan),
    },
    Rule {
        stem: "makefile",
        rest: Rest::Dotted,
        icon: FileIcon::plain(Lucide::Hammer),
    },
    Rule {
        stem: ".env",
        rest: Rest::Dotted,
        icon: ENV,
    },
];

type Index = LazyLock<HashMap<&'static str, FileIcon>>;

fn index<'a>(groups: &[(&[&'a str], FileIcon)]) -> HashMap<&'a str, FileIcon> {
    groups
        .iter()
        .flat_map(|&(keys, icon)| keys.iter().map(move |&key| (key, icon)))
        .collect()
}

static BY_EXTENSION: Index = LazyLock::new(|| index(EXTENSIONS));
static BY_NAME: Index = LazyLock::new(|| index(NAMES));

/// The icon of files that end in `.extension`.
pub(super) fn by_extension(extension: &str) -> Option<FileIcon> {
    with_lowercase(extension, |key| BY_EXTENSION.get(key).copied())
}

/// The icon of the file called `name`, if the name alone says what it is.
pub(super) fn by_name(name: &str) -> Option<FileIcon> {
    with_lowercase(name, |key| {
        BY_NAME.get(key).copied().or_else(|| {
            RULES.iter().find_map(|rule| {
                let rest = key.strip_prefix(rule.stem)?;
                rule.rest.accepts(rest).then_some(rule.icon)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_listed_once() {
        for groups in [EXTENSIONS, NAMES] {
            let listed: usize = groups.iter().map(|(keys, _)| keys.len()).sum();
            assert_eq!(index(groups).len(), listed);
        }
    }

    #[test]
    fn keys_are_written_lowercase_and_fit_the_buffer() {
        for (keys, _) in EXTENSIONS.iter().chain(NAMES) {
            for key in *keys {
                assert_eq!(*key, key.to_ascii_lowercase());
                assert!(key.len() <= super::super::KEY_LIMIT, "{key}");
            }
        }
    }
}
