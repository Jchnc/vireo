//! The icon of a file or a folder: a glyph and a hue, chosen by the active
//! icon theme.
//!
//! A theme says which glyph each name, extension and language gets (see
//! [`vireo_theme::IconTheme`]); this module draws it. A glyph is a line icon
//! from the Lucide family the rest of the interface draws in, or an SVG file of
//! the theme. Its hue is a slot of the color theme's palette, so it follows the
//! color theme, drawn at a reduced [`INTENSITY`] so no file shouts, or a fixed
//! color the icon theme set. Icons with no hue keep the muted color of any other
//! icon.
//!
//! Every surface asks here, so they agree. Answers are remembered by name, so
//! asking for the icon of every visible row of a tree, every frame, costs a hash
//! and no allocation.

mod themes;

use std::path::Path;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::{App, Hsla, SharedString};
use vireo_theme::IconColor;

use crate::theme::{ActiveVireoTheme as _, color};

pub use self::themes::{
    FileLanguage, active_icon_theme_name, icon_theme_names, icon_theme_samples,
    install_icon_themes, select_icon_theme, set_file_language, update_icon_themes,
};

/// How much of its hue a file icon keeps: enough to tell files apart at a
/// glance, not enough to compete with the text beside it.
pub const INTENSITY: f32 = 0.9;

/// What to draw for a file or folder: which glyph, in which hue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileIcon {
    /// Where the glyph is served from.
    path: SharedString,
    color: IconColor,
}

impl FileIcon {
    /// `glyph` in the muted color, as an icon that has no hue.
    pub fn plain(glyph: Lucide) -> Self {
        Self::new(glyph.path(), IconColor::NEUTRAL)
    }

    /// The icon of a file nothing is known about, with no hue.
    pub fn generic() -> Self {
        Self::plain(Lucide::File)
    }

    fn new(path: SharedString, color: IconColor) -> Self {
        Self { path, color }
    }

    /// A folder called `name`, open or closed, as the icon theme draws it.
    pub fn folder(name: &str, open: bool, cx: &App) -> Self {
        themes::folder(name, open, cx)
    }

    /// The icon of the file called `name`: by the whole name, a pattern, the
    /// extension or the language, as the icon theme says. Case does not
    /// matter.
    pub fn of_name(name: &str, cx: &App) -> Self {
        themes::file(name, cx)
    }

    /// The icon of the file at `path`, by its last component.
    pub fn of_path(path: &Path, cx: &App) -> Self {
        path.file_name()
            .and_then(|name| name.to_str())
            .map_or_else(Self::generic, |name| Self::of_name(name, cx))
    }

    /// The glyph, ready to draw: tint it with [`color`](Self::color).
    pub fn glyph(&self) -> Icon {
        Icon::default().path(self.path.clone())
    }

    /// Where the glyph is served from.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The color to draw the glyph in on the active theme, or `None` to keep
    /// the muted color.
    pub fn color(&self, cx: &App) -> Option<Hsla> {
        match self.color {
            IconColor::Tone(tone) => {
                let palette = cx.vireo_theme().file_icon_colors();
                tone.in_palette(&palette)
                    .map(|hue| Hsla::from(color(hue)).opacity(INTENSITY))
            }
            IconColor::Fixed(fixed) => Some(Hsla::from(color(fixed))),
        }
    }
}

impl From<Lucide> for FileIcon {
    /// `glyph` with no hue, for the icons of what is not a file.
    fn from(glyph: Lucide) -> Self {
        Self::plain(glyph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_icon_has_no_hue() {
        let icon = FileIcon::plain(Lucide::Folder);
        assert_eq!(icon.path(), "icons/folder.svg");
        assert_eq!(icon.color, IconColor::NEUTRAL);
        assert_eq!(FileIcon::generic(), FileIcon::plain(Lucide::File));
        assert_eq!(FileIcon::from(Lucide::Folder), icon);
    }
}
