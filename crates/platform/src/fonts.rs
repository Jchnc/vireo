//! Finding the file of a font by the name of its family, for drawing text outside a window: a
//! drawing that is exported as a picture, and words that are turned, which a window cannot draw
//! turned itself.

#[cfg(any(windows, test))]
use std::path::Path;
use std::path::PathBuf;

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

/// Where Unix lists its fonts: fontconfig answers for the family, and what it hands back for one
/// that is not installed is another font, which [`from_fontconfig`] tells from a match.
#[cfg(all(unix, not(target_os = "macos")))]
fn installed(family: &str) -> Option<PathBuf> {
    let output = std::process::Command::new("fc-match")
        .args(["--format", "%{family}|%{file}"])
        .arg(family)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    from_fontconfig(family, &String::from_utf8_lossy(&output.stdout)).filter(|file| file.is_file())
}

/// macOS has no list of its fonts to ask, and no fontconfig: its fonts are files in a few folders,
/// most of them named like their family.
#[cfg(target_os = "macos")]
fn installed(family: &str) -> Option<PathBuf> {
    let user = crate::home_dir().map(|home| home.join("Library/Fonts"));
    let folders = [
        "/System/Library/Fonts",
        "/System/Library/Fonts/Supplemental",
        "/Library/Fonts",
    ]
    .map(PathBuf::from)
    .into_iter()
    .chain(user);
    named_like(family, folders)
}

#[cfg(not(any(windows, unix)))]
fn installed(_family: &str) -> Option<PathBuf> {
    None
}

/// The file in one of `folders` that is named like `family`, with the spaces of the name or
/// without them (`Courier New.ttf`, `Menlo.ttc`, `SFNSMono.ttf`), the first of the folders that
/// has one first. Only the files a picture can be drawn with count, as for fontconfig.
#[cfg(any(target_os = "macos", test))]
fn named_like(family: &str, folders: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    let family = family.trim();
    let joined = family.replace(' ', "");
    folders.into_iter().find_map(|folder| {
        [family, joined.as_str()].into_iter().find_map(|name| {
            ["ttf", "otf", "ttc"]
                .into_iter()
                .map(|extension| folder.join(format!("{name}.{extension}")))
                .find(|file| !name.is_empty() && file.is_file())
        })
    })
}

/// The file in the answer of `fc-match --format '%{family}|%{file}'`, when the font it names is
/// `family` itself. A font lists its family under several names, separated by commas, and a
/// request for a family that is missing is answered with the closest font, which does not
/// count. Only the files a picture can be drawn with count: `.ttf`, `.otf` and `.ttc`.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn from_fontconfig(family: &str, answer: &str) -> Option<PathBuf> {
    let (families, file) = answer.trim().split_once('|')?;
    let wanted = family.trim().to_lowercase();
    let named = families
        .split(',')
        .any(|name| name.trim().to_lowercase() == wanted);
    let file = PathBuf::from(file.trim());
    let drawable = file
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["ttf", "otf", "ttc"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        });
    (named && drawable).then_some(file)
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
    fn fontconfig_answers_for_the_family_asked_for() {
        let answer =
            "DejaVu Sans,DejaVu Sans Book|/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf\n";
        assert_eq!(
            from_fontconfig("dejavu sans", answer),
            Some(PathBuf::from(
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
            ))
        );
        assert_eq!(from_fontconfig("Inter", answer), None);
    }

    #[test]
    fn fontconfig_files_a_picture_cannot_use_are_ignored() {
        assert_eq!(
            from_fontconfig("Fixed", "Fixed|/usr/share/fonts/misc/6x13.pcf.gz"),
            None
        );
        assert_eq!(from_fontconfig("Fixed", "garbage"), None);
    }

    #[test]
    fn a_font_folder_is_searched_for_a_file_named_like_the_family() {
        let first = tempfile::tempdir().expect("folder");
        let second = tempfile::tempdir().expect("folder");
        std::fs::write(second.path().join("Courier New.ttf"), b"").expect("file");
        std::fs::write(second.path().join("SFNSMono.ttf"), b"").expect("file");
        std::fs::write(second.path().join("Menlo.ttc"), b"").expect("file");
        std::fs::write(second.path().join("Notes.txt"), b"").expect("file");
        let folders = || [first.path().to_owned(), second.path().to_owned()];
        assert_eq!(
            named_like("Courier New", folders()),
            Some(second.path().join("Courier New.ttf"))
        );
        assert_eq!(
            named_like("SFNS Mono", folders()),
            Some(second.path().join("SFNSMono.ttf"))
        );
        assert_eq!(
            named_like("Menlo", folders()),
            Some(second.path().join("Menlo.ttc"))
        );
        // A file that is not a font, a family that is missing and a name that is empty.
        assert_eq!(named_like("Notes", folders()), None);
        assert_eq!(named_like("Inter", folders()), None);
        assert_eq!(named_like(" ", folders()), None);
    }

    #[test]
    fn a_family_that_is_not_there_finds_none() {
        let fonts = listed();
        assert_eq!(best_match("Inter", &fonts), None);
        assert_eq!(best_match("Segoe", &fonts), None);
        assert_eq!(best_match("Segoe UIX", &fonts), None);
    }
}
