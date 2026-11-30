//! What the Luau language server is told about Vireo extensions.
//!
//! The scripts of an extension use the `vireo` global, which `luau-lsp` knows
//! nothing about unless it is handed a file that declares it. Extensions carry
//! that file, so the declarations travel with the API version the extension
//! was written for.

use std::path::{Path, PathBuf};

use vireo_ui::form::ButtonKind;
use vireo_ui::toast::Toast;

/// Name of the language, as the registry of languages and of servers has it.
pub(super) const LANGUAGE: &str = "Luau";

/// The page the releases of `luau-lsp` are on.
const RELEASES: &str = "https://github.com/JohnnyMorganz/luau-lsp/releases";

/// The name the notice about the missing server is turned off by.
pub(super) const MISSING_SERVER_HINT: &str = "luau-lsp-missing";

/// The file that makes a folder an extension.
const MANIFEST: &str = "extension.toml";

/// The file that declares the `vireo` global.
const TYPES_FILE: &str = "vireo.d.luau";

/// The folder an extension may keep its declarations in.
const TYPES_FOLDER: &str = "types";

/// The declarations of the `vireo` global that apply to the script `file`: the
/// `vireo.d.luau` next to the `extension.toml` of the closest folder above the
/// script that has one, or in a `types` folder there. `None` for a script that
/// is not part of an extension, or whose extension carries no declarations.
pub(super) fn vireo_types(file: &Path) -> Option<PathBuf> {
    let extension = file
        .ancestors()
        .skip(1)
        .find(|folder| folder.join(MANIFEST).is_file())?;
    [
        extension.join(TYPES_FILE),
        extension.join(TYPES_FOLDER).join(TYPES_FILE),
    ]
    .into_iter()
    .find(|types| types.is_file())
}

/// The argument that makes `luau-lsp` declare the globals `types` holds.
pub(super) fn definitions_argument(types: &Path) -> String {
    format!("--definitions:@vireo={}", types.display())
}

/// What the user is told, once a run unless they turned it off for good, when a Luau file is open and
/// `luau-lsp` is not installed: Luau files are highlighted and folded without it, so it says
/// what the server adds and where to get it.
pub(super) fn missing_server() -> Toast {
    Toast::info(
        "luau-lsp adds completion, hover and diagnostics to Luau files. \
         Install it and run Language Servers: Restart.",
    )
    .title("No Luau language server")
    .action("Get luau-lsp", ButtonKind::Ghost, |_, cx| {
        cx.open_url(RELEASES);
    })
    .action("Don't Show Again", ButtonKind::Ghost, |_, cx| {
        // The window is being updated while its button is pressed.
        cx.defer(|cx| {
            if let Some(target) = crate::windows::last_used(cx) {
                target.update(cx, |this, _, cx| this.dismiss_hint(MISSING_SERVER_HINT, cx));
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn write(path: &Path) {
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(path, "").expect("file");
    }

    #[test]
    fn declarations_next_to_the_manifest_are_found_from_a_nested_script() {
        let dir = tempfile::tempdir().expect("tempdir");
        let extension = dir.path().join("ext");
        write(&extension.join(MANIFEST));
        write(&extension.join(TYPES_FILE));
        write(&extension.join("lib/util/helper.luau"));
        assert_eq!(
            vireo_types(&extension.join("lib/util/helper.luau")),
            Some(extension.join(TYPES_FILE))
        );
    }

    #[test]
    fn declarations_in_the_types_folder_are_found_too() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(&dir.path().join(MANIFEST));
        write(&dir.path().join("types/vireo.d.luau"));
        write(&dir.path().join("init.luau"));
        assert_eq!(
            vireo_types(&dir.path().join("init.luau")),
            Some(dir.path().join("types/vireo.d.luau"))
        );
    }

    #[test]
    fn the_declarations_beside_the_manifest_win() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(&dir.path().join(MANIFEST));
        write(&dir.path().join(TYPES_FILE));
        write(&dir.path().join("types/vireo.d.luau"));
        write(&dir.path().join("init.luau"));
        assert_eq!(
            vireo_types(&dir.path().join("init.luau")),
            Some(dir.path().join(TYPES_FILE))
        );
    }

    #[test]
    fn scripts_outside_an_extension_or_without_declarations_get_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(&dir.path().join("loose/init.luau"));
        write(&dir.path().join("loose/vireo.d.luau"));
        assert_eq!(vireo_types(&dir.path().join("loose/init.luau")), None);
        write(&dir.path().join("bare").join(MANIFEST));
        write(&dir.path().join("bare/init.luau"));
        assert_eq!(vireo_types(&dir.path().join("bare/init.luau")), None);
    }

    #[test]
    fn the_argument_names_the_global_file() {
        assert_eq!(
            definitions_argument(Path::new("ext/vireo.d.luau")),
            "--definitions:@vireo=ext/vireo.d.luau"
        );
    }
}
