//! Finding the file of a font by the name of its family, for drawing text outside a window: a
//! drawing that is exported as a picture, and words that are turned, which a window cannot draw
//! turned itself.

use std::path::{Path, PathBuf};

/// The file of the font family `family` that the system has installed, or else a font the system
/// has for plain text (see [`system_font_file`](crate::system_font_file)). `None` when there is
/// none of either.
pub fn font_file(family: &str) -> Option<PathBuf> {
    installed(family).or_else(crate::system_font_file)
}

/// The installed font whose family is `family`, where the system lists its fonts.
#[cfg(windows)]
fn installed(family: &str) -> Option<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::types::FromRegValue as _;

    const FONTS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts";
    let folder = std::env::var_os("WINDIR").map(|dir| PathBuf::from(dir).join("Fonts"));
    let mut fonts: Vec<(String, PathBuf)> = Vec::new();
    // The fonts of the user are listed with the whole path of their file, the system's by name.
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Ok(key) = RegKey::predef(root).open_subkey(FONTS) else {
            continue;
        };
        for (name, value) in key.enum_values().flatten() {
            let Ok(file) = String::from_reg_value(&value) else {
                continue;
            };
            let file = Path::new(&file);
            let file = if file.is_absolute() {
                file.to_path_buf()
            } else if let Some(folder) = &folder {
                folder.join(file)
            } else {
                continue;
            };
            fonts.push((name, file));
        }
    }
    best_match(family, &fonts)
        .filter(|file| file.is_file())
        .map(Path::to_path_buf)
}

#[cfg(not(windows))]
fn installed(_family: &str) -> Option<PathBuf> {
    None
}

/// The file in `fonts`, each listed under the name the system gives it, that is the regular face
/// of `family`: the one named like it, or else the one named like the most of it, so that
/// "Segoe UI Variable Text" finds "Segoe UI Variable" and not "Segoe UI". A name is the family
/// with the kind of file after it, `Segoe UI (TrueType)`, and a file of several families lists
/// them all: `Cambria & Cambria Math (TrueType)`.
#[cfg(any(windows, test))]
fn best_match<'a>(family: &str, fonts: &'a [(String, PathBuf)]) -> Option<&'a Path> {
    let family = family.trim().to_lowercase();
    let mut best: Option<(usize, &Path)> = None;
    for (listed, file) in fonts {
        let names = listed
            .rsplit_once(" (")
            .map_or(listed.as_str(), |(name, _)| name);
        for name in names.split(" & ") {
            let name = name.trim().to_lowercase();
            let near = family == name
                || family
                    .strip_prefix(&name)
                    .is_some_and(|rest| rest.starts_with(' '));
            if near && best.is_none_or(|(length, _)| name.len() > length) {
                best = Some((name.len(), file));
            }
        }
    }
    best.map(|(_, file)| file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed() -> Vec<(String, PathBuf)> {
        [
            ("Segoe UI (TrueType)", "segoeui.ttf"),
            ("Segoe UI Bold (TrueType)", "segoeuib.ttf"),
            ("Segoe UI Variable (TrueType)", "SegUIVar.ttf"),
            ("Cambria & Cambria Math (TrueType)", "cambria.ttc"),
        ]
        .map(|(name, file)| (name.to_owned(), PathBuf::from(file)))
        .to_vec()
    }

    #[test]
    fn a_family_finds_the_file_named_like_it() {
        let fonts = listed();
        assert_eq!(
            best_match("Segoe UI", &fonts),
            Some(Path::new("segoeui.ttf"))
        );
        assert_eq!(
            best_match("segoe ui", &fonts),
            Some(Path::new("segoeui.ttf"))
        );
        assert_eq!(
            best_match("Cambria Math", &fonts),
            Some(Path::new("cambria.ttc"))
        );
    }

    #[test]
    fn a_family_of_an_optical_size_finds_the_variable_file() {
        let fonts = listed();
        assert_eq!(
            best_match("Segoe UI Variable Text", &fonts),
            Some(Path::new("SegUIVar.ttf"))
        );
    }

    #[test]
    fn a_family_that_is_not_there_finds_none() {
        let fonts = listed();
        assert_eq!(best_match("Inter", &fonts), None);
        assert_eq!(best_match("Segoe", &fonts), None);
        assert_eq!(best_match("Segoe UIX", &fonts), None);
    }
}
