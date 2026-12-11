//! What to tell a person when a script fails for want of a permission it did not declare.
//!
//! The functions a permission gives are not there without it, so the script's own error says
//! only that it indexed or called nothing. An extension written before a permission existed
//! (`process`, `files:write`, `webview`) hits this the day a newer Vireo runs it. The hint reads
//! the line of the script the error points at, finds what it used, and names the permission and
//! where it goes.

use std::path::Path;

use crate::contributions::Permission;
use crate::manifest::Manifest;
use crate::site::script_site;

/// What a permission gives: how a line of a script reaches it, as written, and the table of
/// `vireo` that is missing.
const GATED: [(Permission, &str, &str); 11] = [
    (Permission::Network, "vireo.http", "vireo.http"),
    (Permission::Process, "vireo.process", "vireo.process"),
    (Permission::Process, "vireo.terminals", "vireo.terminals"),
    (Permission::Process, "vireo.tasks", "vireo.tasks"),
    (Permission::Webview, "vireo.webview", "vireo.webview"),
    (
        Permission::ClipboardRead,
        "clipboard.read",
        "vireo.clipboard",
    ),
    (
        Permission::FilesWrite,
        "workspace.write_file",
        "vireo.workspace",
    ),
    (
        Permission::FilesWrite,
        "workspace.create_dir",
        "vireo.workspace",
    ),
    (
        Permission::FilesWrite,
        "workspace.apply_edit",
        "vireo.workspace",
    ),
    (
        Permission::FilesWrite,
        "workspace.rename",
        "vireo.workspace",
    ),
    (
        Permission::FilesWrite,
        "workspace.delete",
        "vireo.workspace",
    ),
];

/// The line of the script `message` points at, read from the folder of the extension.
fn line_of_error(message: &str, id: &str, dir: &Path) -> Option<String> {
    let site = script_site(message, id)?;
    let text = std::fs::read_to_string(dir.join(&site.file)).ok()?;
    text.lines()
        .nth(site.line.checked_sub(1)?)
        .map(str::to_owned)
}

/// The sentence to add to `message`, the error of a script of the extension with `manifest` in
/// `dir`, when the line it points at uses what a permission the extension lacks would have
/// given.
pub(crate) fn permission_hint(message: &str, manifest: &Manifest, dir: &Path) -> Option<String> {
    if !message.contains("nil") {
        return None;
    }
    let line = line_of_error(message, &manifest.id, dir)?;
    let (permission, _, table) = GATED
        .into_iter()
        .filter(|(_, used, _)| line.contains(used))
        .find(|(permission, ..)| !manifest.has_permission(*permission))?;
    let name = permission.name();
    Some(format!(
        "{table} needs the `{name}` permission, which extension.toml does not declare. Add it \
         to `permissions` (`permissions = [\"{name}\"]`) and reload the extension."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(permissions: &str) -> Manifest {
        let text =
            format!("id = \"acme.demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\n{permissions}\n");
        Manifest::parse(&text, Path::new("extension.toml")).expect("a valid manifest")
    }

    /// An extension folder whose `init.luau` is `script`.
    fn folder(script: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary folder");
        std::fs::write(dir.path().join("init.luau"), script).expect("a script");
        dir
    }

    const NIL: &str =
        "command `acme.demo.run` failed: acme.demo/init.luau:2: attempt to call a nil value";

    #[test]
    fn using_a_table_a_permission_gives_names_that_permission() {
        let dir = folder("local x = 1\nvireo.process.run({ \"ls\" }, function() end)\n");
        let hint = permission_hint(NIL, &manifest("permissions = [\"network\"]"), dir.path())
            .expect("a hint");
        assert!(hint.contains("vireo.process"), "{hint}");
        assert!(hint.contains("`process` permission"), "{hint}");
        assert!(hint.contains("extension.toml"), "{hint}");
    }

    #[test]
    fn calling_a_write_function_that_is_not_there_names_files_write() {
        for call in [
            "vireo.workspace.write_file(a, b, c)",
            "vireo.workspace.delete(a, c)",
        ] {
            let dir = folder(&format!("local x = 1\n{call}\n"));
            let hint = permission_hint(NIL, &manifest(""), dir.path()).expect("a hint");
            assert!(hint.contains("`files:write`"), "{hint}");
        }
    }

    #[test]
    fn reading_the_clipboard_without_its_permission_names_it() {
        let dir = folder(
            "local x = 1
vireo.clipboard.read(f)
",
        );
        let hint = permission_hint(NIL, &manifest(""), dir.path()).expect("a hint");
        assert!(hint.contains("`clipboard:read`"), "{hint}");
    }

    #[test]
    fn nothing_is_added_when_the_permission_is_declared_or_the_error_is_another() {
        let dir = folder("local x = 1\nvireo.process.run({}, f)\n");
        let process = manifest("permissions = [\"process\"]");
        assert_eq!(permission_hint(NIL, &process, dir.path()), None);
        // The line is something else.
        let other = folder("local x = 1\nlocal y = nothing.here()\n");
        assert_eq!(permission_hint(NIL, &manifest(""), other.path()), None);
        // The error does not point at a script, or is not about nothing.
        assert_eq!(
            permission_hint("attempt to call a nil value", &manifest(""), dir.path()),
            None
        );
        assert_eq!(
            permission_hint(
                "acme.demo/init.luau:2: bad argument #1 to 'run'",
                &manifest(""),
                dir.path()
            ),
            None
        );
    }
}
