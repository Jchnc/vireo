//! The item every menu of a file or folder shares for showing it in the file manager of the
//! system, which each system calls its own way.

use std::path::PathBuf;

use gpui_kit::assets::IconName;

use super::MenuItem;

/// What the item that shows a file or folder in the file manager of the system is called.
#[must_use]
pub const fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(windows) {
        "Reveal in File Explorer"
    } else {
        "Reveal in File Manager"
    }
}

/// The item that shows `path` in the file manager of the system.
///
/// It is drawn disabled for a path that means nothing to the local file manager, as one on a
/// remote machine does.
#[must_use]
pub fn reveal_item(path: PathBuf, local: bool) -> MenuItem {
    MenuItem::new(reveal_label())
        .icon(IconName::FolderOpen)
        .disabled(!local)
        .on_click(move |_, cx| cx.reveal_path(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_label_names_the_file_manager_of_the_system() {
        let label = reveal_label();
        assert!(label.starts_with("Reveal in "));
        if cfg!(windows) {
            assert_eq!(label, "Reveal in File Explorer");
        }
    }
}
