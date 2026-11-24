//! The icon of a file: a glyph from the Lucide family the rest of the
//! interface draws in, and a hue that tells the language or kind of file.
//!
//! Every glyph is a line icon of the same stroke and size, so a tree of mixed
//! files stays quiet; the hue comes from the theme's
//! [`FileIconColors`](vireo_theme::FileIconColors) and is drawn at a reduced
//! [`INTENSITY`], so no file shouts. Files with no hue, and folders, keep the
//! muted color of any other icon.
//!
//! The lookup matches the extension, or a well-known name, in a table built
//! once. It lowercases into a small buffer on the stack, so asking for the
//! icon of every visible row of a tree costs no allocation.

mod table;

use std::path::Path;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::{App, Hsla};
use vireo_theme::{Color, FileIconColors};

use crate::theme::{ActiveVireoTheme as _, color};

/// How much of its hue a file icon keeps: enough to tell files apart at a
/// glance, not enough to compete with the text beside it.
pub const INTENSITY: f32 = 0.9;

/// The longest name or extension the tables hold; anything longer matches
/// nothing and takes the generic icon.
const KEY_LIMIT: usize = 32;

/// The hue of a file icon, a slot of the theme's palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    /// The muted color of an ordinary icon.
    Neutral,
    /// The theme's red.
    Red,
    /// The theme's orange.
    Orange,
    /// The theme's yellow.
    Yellow,
    /// The theme's green.
    Green,
    /// The theme's teal.
    Teal,
    /// The theme's cyan.
    Cyan,
    /// The theme's blue.
    Blue,
    /// The theme's violet.
    Violet,
    /// The theme's pink.
    Pink,
}

impl Tone {
    /// The color of the hue in `palette`; `None` for [`Tone::Neutral`].
    pub fn in_palette(self, palette: &FileIconColors) -> Option<Color> {
        match self {
            Self::Neutral => None,
            Self::Red => Some(palette.red),
            Self::Orange => Some(palette.orange),
            Self::Yellow => Some(palette.yellow),
            Self::Green => Some(palette.green),
            Self::Teal => Some(palette.teal),
            Self::Cyan => Some(palette.cyan),
            Self::Blue => Some(palette.blue),
            Self::Violet => Some(palette.violet),
            Self::Pink => Some(palette.pink),
        }
    }
}

/// What to draw for a file or folder: which glyph, in which hue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIcon {
    glyph: Lucide,
    tone: Tone,
}

impl FileIcon {
    /// The icon of a file nothing is known about.
    pub const GENERIC: Self = Self::plain(Lucide::File);

    /// `glyph` in the muted color, as an icon that has no hue.
    pub const fn plain(glyph: Lucide) -> Self {
        Self::new(glyph, Tone::Neutral)
    }

    /// `glyph` in the hue `tone`.
    pub const fn new(glyph: Lucide, tone: Tone) -> Self {
        Self { glyph, tone }
    }

    /// A folder, open or closed. Folders have no hue.
    pub const fn folder(open: bool) -> Self {
        Self::plain(if open {
            Lucide::FolderOpen
        } else {
            Lucide::Folder
        })
    }

    /// The icon of the file called `name`: a well-known name such as
    /// `Cargo.toml` or `.gitignore` first, then the extension. Case does not
    /// matter.
    pub fn of_name(name: &str) -> Self {
        table::by_name(name)
            .or_else(|| extension(name).and_then(table::by_extension))
            .unwrap_or(Self::GENERIC)
    }

    /// The icon of the file at `path`, by its last component.
    pub fn of_path(path: &Path) -> Self {
        path.file_name()
            .and_then(|name| name.to_str())
            .map_or(Self::GENERIC, Self::of_name)
    }

    /// The glyph.
    pub const fn glyph(self) -> Lucide {
        self.glyph
    }

    /// The hue.
    pub const fn tone(self) -> Tone {
        self.tone
    }

    /// The color to draw the glyph in on the active theme, or `None` to keep
    /// the muted color.
    pub fn color(self, cx: &App) -> Option<Hsla> {
        let palette = cx.vireo_theme().file_icon_colors();
        self.tone
            .in_palette(&palette)
            .map(|hue| Hsla::from(color(hue)).opacity(INTENSITY))
    }
}

impl From<Lucide> for FileIcon {
    /// `glyph` with no hue, for the icons of what is not a file.
    fn from(glyph: Lucide) -> Self {
        Self::plain(glyph)
    }
}

/// The extension of `name`, if it has one. A name that only starts with a dot,
/// such as `.gitignore`, is a dotfile and has none.
fn extension(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && !extension.is_empty()).then_some(extension)
}

/// Hands `lookup` the lowercase form of `key` without allocating, or returns
/// `None` for one too long to be in a table.
fn with_lowercase<T>(key: &str, lookup: impl FnOnce(&str) -> Option<T>) -> Option<T> {
    let mut buffer = [0_u8; KEY_LIMIT];
    let bytes = buffer.get_mut(..key.len())?;
    bytes.copy_from_slice(key.as_bytes());
    // Only ASCII letters change, so the bytes stay valid UTF-8.
    bytes.make_ascii_lowercase();
    lookup(std::str::from_utf8(bytes).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> (Lucide, Tone) {
        let icon = FileIcon::of_name(name);
        (icon.glyph(), icon.tone())
    }

    #[test]
    fn the_extension_picks_the_language() {
        assert_eq!(named("main.rs"), (Lucide::FileCode, Tone::Orange));
        assert_eq!(named("app.ts"), (Lucide::FileCode, Tone::Blue));
        assert_eq!(named("app.tsx"), (Lucide::FileCode, Tone::Cyan));
        assert_eq!(named("app.js"), (Lucide::FileCode, Tone::Yellow));
        assert_eq!(named("tool.py"), (Lucide::FileCode, Tone::Green));
        assert_eq!(named("main.go"), (Lucide::FileCode, Tone::Teal));
        assert_eq!(named("lib.cpp"), (Lucide::FileCode, Tone::Blue));
        assert_eq!(named("Program.cs"), (Lucide::FileCode, Tone::Violet));
        assert_eq!(named("Main.java"), (Lucide::FileCode, Tone::Red));
        assert_eq!(named("index.html"), (Lucide::FileCode, Tone::Orange));
        assert_eq!(named("site.scss"), (Lucide::FileCode, Tone::Pink));
    }

    #[test]
    fn data_and_documents_have_their_own_glyphs() {
        assert_eq!(named("data.json").0, Lucide::FileBraces);
        assert_eq!(named("ci.yml").0, Lucide::FileCog);
        assert_eq!(named("rustfmt.toml").0, Lucide::FileCog);
        assert_eq!(named("notes.md").0, Lucide::FileText);
        assert_eq!(named("notes.txt"), (Lucide::FileText, Tone::Neutral));
        assert_eq!(named("schema.sql").0, Lucide::Database);
        assert_eq!(named("build.sh").0, Lucide::FileTerminal);
        assert_eq!(named("profile.ps1").0, Lucide::FileTerminal);
        assert_eq!(named("logo.png").0, Lucide::FileImage);
        assert_eq!(named("bundle.zip").0, Lucide::FileArchive);
        assert_eq!(named("inter.woff2").0, Lucide::FileType);
        assert_eq!(named("yarn.lock").0, Lucide::FileLock);
    }

    #[test]
    fn well_known_names_beat_the_extension() {
        assert_eq!(named("Cargo.toml"), (Lucide::Package, Tone::Orange));
        assert_eq!(named("package.json"), (Lucide::Package, Tone::Red));
        assert_eq!(named("Makefile"), (Lucide::Hammer, Tone::Neutral));
        assert_eq!(named(".gitignore"), (Lucide::GitBranch, Tone::Neutral));
        assert_eq!(named("package-lock.json").0, Lucide::FileLock);
        assert_eq!(named("tsconfig.json").0, Lucide::FileCog);
    }

    #[test]
    fn readme_and_license_match_with_or_without_an_extension() {
        for name in ["README", "README.md", "readme.txt", "Readme.rst"] {
            assert_eq!(named(name), (Lucide::BookOpen, Tone::Teal), "{name}");
        }
        for name in ["LICENSE", "LICENSE-MIT", "license_apache", "LICENSE.txt"] {
            assert_eq!(named(name), (Lucide::Scale, Tone::Neutral), "{name}");
        }
        // Not documents about the project.
        assert_eq!(named("readme-banner.png").0, Lucide::FileImage);
        assert_eq!(named("readme.rs").0, Lucide::FileCode);
    }

    #[test]
    fn name_variants_share_the_icon_of_their_family() {
        for name in ["Dockerfile", "Dockerfile.dev", "docker-compose.yml"] {
            assert_eq!(named(name), (Lucide::Container, Tone::Cyan), "{name}");
        }
        for name in [".env", ".env.local", ".ENV.example"] {
            assert_eq!(named(name), (Lucide::FileKey, Tone::Green), "{name}");
        }
        assert_eq!(named("prod.env"), (Lucide::FileKey, Tone::Green));
        assert_eq!(named(".envrc"), (Lucide::File, Tone::Neutral));
        for name in ["Makefile.am", "rules.mk"] {
            assert_eq!(named(name), (Lucide::Hammer, Tone::Neutral), "{name}");
        }
    }

    #[test]
    fn project_files_of_tools_have_icons() {
        for name in [".prettierignore", ".eslintignore", ".npmignore"] {
            assert_eq!(named(name), (Lucide::Ban, Tone::Neutral), "{name}");
        }
        for name in [".nvmrc", ".node-version"] {
            assert_eq!(named(name), (Lucide::FileCog, Tone::Green), "{name}");
        }
        for name in [".yarnrc", ".gitattributes", ".gitmodules", ".editorconfig"] {
            assert_ne!(named(name), (Lucide::File, Tone::Neutral), "{name}");
        }
        assert_eq!(named("CODEOWNERS").0, Lucide::Users);
        assert_eq!(named("Procfile").0, Lucide::FileTerminal);
        assert_eq!(named("LICENSE").0, Lucide::Scale);
    }

    #[test]
    fn case_does_not_matter() {
        assert_eq!(named("MAIN.RS"), named("main.rs"));
        assert_eq!(named("Cargo.TOML"), named("cargo.toml"));
        assert_eq!(named("MAKEFILE"), named("Makefile"));
        assert_eq!(named("DOCKERFILE"), named("Dockerfile"));
        assert_eq!(named("Photo.JPG"), named("photo.jpg"));
    }

    #[test]
    fn unknown_files_take_the_generic_icon() {
        for name in [
            "",
            "data.xyz",
            "LICENSEE",
            "no_extension",
            "trailing.",
            "x".repeat(80).as_str(),
        ] {
            assert_eq!(FileIcon::of_name(name), FileIcon::GENERIC, "{name:?}");
        }
    }

    #[test]
    fn dotfiles_have_no_extension() {
        assert_eq!(extension(".gitignore"), None);
        assert_eq!(extension(".rs"), None);
        assert_eq!(extension("a.rs"), Some("rs"));
        assert_eq!(extension("a.tar.gz"), Some("gz"));
        assert_eq!(extension("trailing."), None);
        // A hidden file with an extension still has one.
        assert_eq!(named(".eslintrc.json").0, Lucide::FileBraces);
        assert_eq!(named(".config.rs").0, Lucide::FileCode);
        assert_eq!(named(".rs"), (Lucide::File, Tone::Neutral));
    }

    #[test]
    fn only_the_last_extension_counts() {
        assert_eq!(named("app.test.ts"), named("app.ts"));
        assert_eq!(named("types.d.ts"), named("app.ts"));
        assert_eq!(named("backup.rs.bak"), (Lucide::File, Tone::Neutral));
        assert_eq!(named("site.tar.gz").0, Lucide::FileArchive);
    }

    #[test]
    fn paths_use_the_last_component() {
        let icon = FileIcon::of_path(Path::new("/work/src/main.rs"));
        assert_eq!(icon, FileIcon::of_name("main.rs"));
        assert_eq!(
            FileIcon::of_path(Path::new("/work/Cargo.toml")).glyph(),
            Lucide::Package
        );
        assert_eq!(FileIcon::of_path(Path::new("")), FileIcon::GENERIC);
    }

    #[test]
    fn folders_have_no_hue() {
        assert_eq!(FileIcon::folder(true).glyph(), Lucide::FolderOpen);
        assert_eq!(FileIcon::folder(false).glyph(), Lucide::Folder);
        assert_eq!(FileIcon::folder(true).tone(), Tone::Neutral);
        assert_eq!(FileIcon::folder(false).tone(), Tone::Neutral);
    }

    #[test]
    fn non_ascii_names_are_safe() {
        assert_eq!(FileIcon::of_name("ñandú.rs"), FileIcon::of_name("a.rs"));
        assert_eq!(FileIcon::of_name("日本語"), FileIcon::GENERIC);
        assert_eq!(FileIcon::of_name("é.RS"), FileIcon::of_name("a.rs"));
    }

    #[test]
    fn every_hue_has_a_color() {
        let palette = FileIconColors {
            red: Color::rgb(1, 0, 0),
            orange: Color::rgb(2, 0, 0),
            yellow: Color::rgb(3, 0, 0),
            green: Color::rgb(4, 0, 0),
            teal: Color::rgb(5, 0, 0),
            cyan: Color::rgb(6, 0, 0),
            blue: Color::rgb(7, 0, 0),
            violet: Color::rgb(8, 0, 0),
            pink: Color::rgb(9, 0, 0),
        };
        assert_eq!(Tone::Neutral.in_palette(&palette), None);
        let hues = [
            Tone::Red,
            Tone::Orange,
            Tone::Yellow,
            Tone::Green,
            Tone::Teal,
            Tone::Cyan,
            Tone::Blue,
            Tone::Violet,
            Tone::Pink,
        ];
        let reds: Vec<u8> = hues
            .iter()
            .map(|tone| tone.in_palette(&palette).expect("a hue").r)
            .collect();
        assert_eq!(reds, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }
}
