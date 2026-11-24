//! The SVG files of an icon theme.
//!
//! A file named by `"svg"` is read once, when the theme loads, and from then
//! on goes by an asset path made of a hash of its content. Two themes that
//! carry the same drawing share one path, and an edited file gets a new path,
//! which is what makes the renderer, which keeps drawings by path, show it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path};
use std::sync::Arc;

use super::format::IconThemeFile;
use crate::error::IconThemeError;

/// The folder of the asset source the SVG files of themes are served from.
pub const ASSET_DIR: &str = "file-icons";

/// The largest file taken for an icon: a glyph is a few hundred bytes.
const LIMIT: usize = 64 * 1024;

/// Where the SVG files a theme names are read from.
pub(super) trait Files {
    /// The content of the file at `relative`, which the caller has checked
    /// stays inside the theme's folder.
    fn read(&self, relative: &Path) -> Result<Vec<u8>, IconThemeError>;
}

/// The folder a theme file is in.
pub(super) struct Folder<'a>(pub &'a Path);

impl Files for Folder<'_> {
    fn read(&self, relative: &Path) -> Result<Vec<u8>, IconThemeError> {
        Ok(fs::read(self.0.join(relative))?)
    }
}

/// Reads the SVG files `file` names, and rewrites each name into the asset
/// path of its content; returns the files by that path.
pub(super) fn load(
    file: &mut IconThemeFile,
    files: &dyn Files,
) -> Result<BTreeMap<Arc<str>, Arc<[u8]>>, IconThemeError> {
    let mut loaded = BTreeMap::new();
    for def in file.icons.values_mut() {
        let Some(name) = def.svg.take() else {
            continue;
        };
        let relative = relative_svg(&name)?;
        let bytes = files.read(relative)?;
        if bytes.len() > LIMIT || !looks_like_svg(&bytes) {
            return Err(IconThemeError::BadSvg(name));
        }
        let path: Arc<str> = format!("{ASSET_DIR}/{:016x}.svg", fingerprint(&bytes)).into();
        def.svg = Some(path.to_string());
        loaded.insert(path, Arc::from(bytes));
    }
    Ok(loaded)
}

/// `name` as a path that stays inside the folder it is relative to.
fn relative_svg(name: &str) -> Result<&Path, IconThemeError> {
    let path = Path::new(name);
    let inside = path
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    let svg = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));
    if inside && svg {
        Ok(path)
    } else {
        Err(IconThemeError::BadSvgPath(name.to_owned()))
    }
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    bytes.windows(4).any(|window| window == b"<svg")
}

/// FNV-1a: stable across runs and builds, unlike the standard hasher.
fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nothing;

    impl Files for Nothing {
        fn read(&self, _: &Path) -> Result<Vec<u8>, IconThemeError> {
            Ok(b"<svg viewBox=\"0 0 24 24\"/>".to_vec())
        }
    }

    fn themed(svg: &str) -> IconThemeFile {
        serde_json::from_str(&format!(
            r#"{{ "name": "T", "icons": {{ "a": {{ "svg": "{svg}" }} }} }}"#
        ))
        .expect("valid")
    }

    #[test]
    fn a_file_name_becomes_the_path_of_its_content() {
        let mut file = themed("a.svg");
        let loaded = load(&mut file, &Nothing).expect("loads");
        let path = file.icons["a"].svg.clone().expect("rewritten");
        assert!(path.starts_with("file-icons/"), "{path}");
        assert_eq!(Path::new(&path).extension(), Some("svg".as_ref()));
        assert_eq!(loaded.len(), 1);
        assert!(loaded.contains_key(path.as_str()));
        let mut again = themed("elsewhere/b.svg");
        load(&mut again, &Nothing).expect("loads");
        assert_eq!(again.icons["a"].svg, file.icons["a"].svg);
    }

    #[test]
    fn paths_leave_the_folder_or_are_not_svgs_are_refused() {
        for name in ["../a.svg", "/a.svg", "a.png", "a", "dir/../../a.svg"] {
            let mut file = themed(name);
            assert!(
                matches!(
                    load(&mut file, &Nothing),
                    Err(IconThemeError::BadSvgPath(_))
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn a_file_that_is_no_svg_is_refused() {
        struct Text;
        impl Files for Text {
            fn read(&self, _: &Path) -> Result<Vec<u8>, IconThemeError> {
                Ok(b"hello".to_vec())
            }
        }
        let mut file = themed("a.svg");
        assert!(matches!(
            load(&mut file, &Text),
            Err(IconThemeError::BadSvg(_))
        ));
    }
}
