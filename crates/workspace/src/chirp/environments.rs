//! The environments of the HTTP client, read with their secrets and written without them.
//!
//! A variable whose name says it is a secret (`token`, `auth.password`, `api_key`) is not left in
//! the private file of environments: its value goes to the keychain and the file holds a
//! placeholder, in the place it was found, with the rest of the file as it was. A variable of that
//! file can also be made a secret by choice, and be made plain again, which is what the lock of a
//! variable in the request tab does. Reading the environments puts the secrets back.
//!
//! The shared file is never written. It is what a project commits and its people use as it is, so
//! a placeholder that only this machine's keychain can answer would break it for them. Secrets
//! found in it are left where they are and are only reported, for the person to move them to the
//! private file.

use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;
use vireo_chirp::env::{Definition, Environments, Origin, SHARED, looks_secret};
use vireo_chirp::secrets::{is_plain_secret, placeholder, placeholder_id};

use super::vault::{Owner, Vault};
use crate::settings::set_member;

/// A string of a file with the places it is at: the set, then the names down to it.
struct Leaf {
    parts: Vec<String>,
    value: String,
}

impl Leaf {
    /// The name of the variable, as the requests call it.
    fn name(&self) -> String {
        self.parts[1..].join(".")
    }
}

/// The strings of the environments in `value`, which is the content of a file.
fn leaves(value: &Value) -> Vec<Leaf> {
    fn walk(parts: &mut Vec<String>, value: &Value, out: &mut Vec<Leaf>) {
        match value {
            Value::Object(members) => {
                for (key, member) in members {
                    parts.push(key.clone());
                    walk(parts, member, out);
                    parts.pop();
                }
            }
            Value::String(text) if parts.len() > 1 => out.push(Leaf {
                parts: parts.clone(),
                value: text.clone(),
            }),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&mut Vec::new(), value, &mut out);
    out
}

/// `text`, the content of an environments file, with each of the strings at `edits` replaced,
/// the rest of it left as it was. `None` when the text is not a JSON object, or the edit could
/// not be made exactly: what the file means is never changed by it.
fn rewrite(text: &str, edits: &[(Vec<String>, String)]) -> Option<String> {
    let before: Value = serde_json::from_str(text).ok()?;
    let mut expected = before.clone();
    let mut written = text.to_owned();
    for (parts, value) in edits {
        let mut at = &mut expected;
        for part in parts {
            at = at.get_mut(part.as_str())?;
        }
        *at = Value::String(value.clone());
        let names: Vec<&str> = parts.iter().map(String::as_str).collect();
        written = set_member(&written, &names, &Value::String(value.clone()));
    }
    let after: Value = serde_json::from_str(&written).ok()?;
    (after == expected).then_some(written)
}

/// `text` with the values of the variables that are named like secrets moved to the keychain by
/// `keep`, which gives the id of each. `None` when there is nothing to move, or it could not be
/// done safely.
pub(super) fn conceal(text: &str, keep: &mut impl FnMut(&str) -> Option<String>) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let wanted: Vec<Leaf> = leaves(&value)
        .into_iter()
        .filter(|leaf| looks_secret(&leaf.name()) && is_plain_secret(&leaf.value))
        .collect();
    if wanted.is_empty() {
        return None;
    }
    // Whether the file can be changed that way is found out before anything is kept.
    let trial: Vec<_> = wanted
        .iter()
        .map(|leaf| (leaf.parts.clone(), placeholder("-")))
        .collect();
    rewrite(text, &trial)?;
    let edits: Vec<_> = wanted
        .into_iter()
        .filter_map(|leaf| Some((leaf.parts, placeholder(&keep(&leaf.value)?))))
        .collect();
    if edits.is_empty() {
        return None;
    }
    rewrite(text, &edits)
}

/// `text` with the variable `name` of the set `set` (which is `None` for the shared one) made a
/// secret, as `keep` says where it is kept, or made plain again with the value `plain` gives for
/// the id of its placeholder. `None` when the variable is not there, is as asked already, or
/// could not be changed safely.
fn toggle(
    text: &str,
    set: Option<&str>,
    name: &str,
    secret: bool,
    mut change: impl FnMut(&str) -> Option<String>,
) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let set = set.unwrap_or(SHARED);
    let leaf = leaves(&value)
        .into_iter()
        .find(|leaf| leaf.parts[0] == set && leaf.name() == name)?;
    let new = if secret {
        is_plain_secret(&leaf.value).then(|| change(&leaf.value).map(|id| placeholder(&id)))??
    } else {
        change(placeholder_id(&leaf.value)?)?
    };
    rewrite(text, &[(leaf.parts, new)])
}

/// The names of the variables of the environments file `text` that are named like secrets and hold
/// their value in plain text, each once and in order, as `set.name`, the set of the shared
/// variables being `$shared`.
fn exposed(text: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut names: Vec<String> = leaves(&value)
        .into_iter()
        .filter(|leaf| looks_secret(&leaf.name()) && is_plain_secret(&leaf.value))
        .map(|leaf| leaf.parts.join("."))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Whether the file `origin` names may be written by Vireo: the private one, which stays on this
/// machine, and never the one a project shares.
fn is_ours_to_write(origin: Origin) -> bool {
    origin == Origin::Private
}

/// Writes `text` over the file `name` of `folder`, when it still holds `old`: what was written
/// since, by an editor or another program, is not overwritten. Whether it was written.
fn write_over(folder: &Path, name: &str, old: &str, text: &str) -> bool {
    let path = folder.join(name);
    if vireo_fs::read_plain_string(&path, vireo_chirp::env::FILE_LIMIT)
        .ok()
        .as_deref()
        != Some(old)
    {
        return false;
    }
    match std::fs::write(&path, text) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(%error, file = %path.display(), "the environments were not written");
            false
        }
    }
}

/// What reading the environments of a folder found.
#[derive(Default)]
pub(crate) struct Loaded {
    pub environments: Environments,
    /// The variables of the shared file that hold a secret in plain text, which it is left to the
    /// person to move to the private file; see [`exposed`].
    pub exposed: Vec<String>,
}

/// The environments that `directory` is sent in, which are the files in it or the nearest folder
/// above it, up to `root`. The values of variables of the private file that are named like
/// secrets are moved to the keychain and the file is written without them; the secrets are put
/// back in what is returned. The shared file is left as it is, and what secrets it holds are
/// said in what is returned. Blocks on the disk and the keychain.
pub(crate) fn load(vault: &Vault, directory: &Path, root: Option<&Path>) -> Loaded {
    let Some(mut files) = Environments::find_files(directory, root) else {
        return Loaded::default();
    };
    let owner = Owner::Environments(files.folder.clone());
    if is_ours_to_write(Origin::Private)
        && let Some(old) = files.private.clone()
        && let Some(concealed) = conceal(&old, &mut |secret| vault.keep(&owner, secret))
        && write_over(&files.folder, Origin::Private.file(), &old, &concealed)
    {
        files.private = Some(concealed);
    }
    let exposed = files.public.as_deref().map(exposed).unwrap_or_default();
    let mut environments = Environments::from_files(&files);
    let ids: Vec<String> = environments.secret_ids().into_iter().collect();
    environments.reveal(vault.lookup(&owner, &ids));
    // What the files no longer name is forgotten, such as the secret of a variable that was
    // deleted or given another value.
    vault.needs(&owner, ids.into_iter().collect::<HashSet<_>>());
    Loaded {
        environments,
        exposed,
    }
}

/// Makes the variable `name` of `environment`, which `defined` says where it is, a secret that is
/// kept in the keychain, or plain text again. Whether the file was changed: a variable of the
/// shared file is never changed. Blocks on the disk and the keychain.
pub(crate) fn set_secret(
    vault: &Vault,
    folder: &Path,
    defined: &Definition,
    name: &str,
    secret: bool,
) -> bool {
    if !is_ours_to_write(defined.origin) {
        return false;
    }
    let owner = Owner::Environments(folder.to_path_buf());
    let Ok(old) = vireo_fs::read_plain_string(
        &folder.join(defined.origin.file()),
        vireo_chirp::env::FILE_LIMIT,
    ) else {
        return false;
    };
    let changed = toggle(&old, defined.set.as_deref(), name, secret, |value| {
        if secret {
            vault.keep(&owner, value)
        } else {
            vault.get(value).map(|secret| secret.to_string())
        }
    });
    changed.is_some_and(|text| write_over(folder, defined.origin.file(), &old, &text))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use vireo_chirp::env::{PRIVATE_FILE, PUBLIC_FILE};
    use vireo_chirp::secrets::ids_in;
    use vireo_remote::{CredentialStore, MemoryStore};

    use super::*;

    const FILE: &str = "{\n  \"$shared\": { \"version\": \"v1\" },\n  \"dev\": {\n    \"host\": \"http://localhost\",\n    \"auth\": { \"token\": \"abc\", \"user\": \"ada\" },\n    \"api_key\": \"k-1\",\n    \"keyboard\": \"qwerty\"\n  }\n}\n";

    /// What keeps secrets, giving the ids `s1`, `s2`, ... to what it is given.
    fn counting() -> impl FnMut(&str) -> Option<String> {
        let mut kept = 0;
        move |_| {
            kept += 1;
            Some(format!("s{kept}"))
        }
    }

    fn written(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(PRIVATE_FILE)).unwrap()
    }

    #[test]
    fn the_values_named_like_secrets_become_placeholders_and_the_rest_stays_as_written() {
        let mut keep = counting();
        let text = conceal(FILE, &mut keep).unwrap();
        // The values, quoted as JSON writes them: a random id can hold `abc` too.
        assert!(
            !text.contains("\"abc\"") && !text.contains("\"k-1\""),
            "{text}"
        );
        assert!(
            text.contains("\"token\": \"{{vireo-secret:s1}}\""),
            "{text}"
        );
        assert!(
            text.contains("\"api_key\": \"{{vireo-secret:s2}}\""),
            "{text}"
        );
        // Nothing else moved: not the layout, the other values or the order of the keys.
        let plain = text
            .replace("{{vireo-secret:s1}}", "abc")
            .replace("{{vireo-secret:s2}}", "k-1");
        assert_eq!(plain, FILE);
        // A second time there is nothing to move.
        assert_eq!(conceal(&text, &mut keep), None);
    }

    #[test]
    fn a_secret_the_keychain_refuses_stays_where_it_is() {
        assert_eq!(conceal(FILE, &mut |_| None), None);
        // A file that is not environments at all is left alone.
        assert_eq!(conceal("[1]", &mut |_| Some("x".to_owned())), None);
        assert_eq!(conceal("{", &mut |_| Some("x".to_owned())), None);
    }

    #[test]
    fn a_variable_that_is_a_reference_to_another_is_not_a_secret_to_keep() {
        let text = r#"{ "dev": { "token": "{{other}}", "password": "" } }"#;
        assert_eq!(conceal(text, &mut |_| Some("x".to_owned())), None);
    }

    #[test]
    fn a_variable_is_made_secret_and_plain_again_in_its_place() {
        let secret = toggle(FILE, Some("dev"), "host", true, |value| {
            assert_eq!(value, "http://localhost");
            Some("h1".to_owned())
        })
        .unwrap();
        assert!(
            secret.contains("\"host\": \"{{vireo-secret:h1}}\""),
            "{secret}"
        );
        // Already so: nothing to do.
        let again = toggle(&secret, Some("dev"), "host", true, |_| {
            Some("h2".to_owned())
        });
        assert_eq!(again, None);

        let plain = toggle(&secret, Some("dev"), "host", false, |id| {
            assert_eq!(id, "h1");
            Some("http://localhost".to_owned())
        })
        .unwrap();
        assert_eq!(plain, FILE);
        // A nested variable is found by the name the requests give it, and a shared one by its
        // set; one that is not there is not made up.
        let keep = |_: &str| Some("x".to_owned());
        assert!(toggle(FILE, Some("dev"), "auth.user", true, keep).is_some());
        assert!(toggle(FILE, None, "version", true, keep).is_some());
        assert_eq!(toggle(FILE, Some("prod"), "host", true, keep), None);
    }

    #[test]
    fn the_secrets_come_back_when_the_files_are_read_and_unused_ones_are_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PRIVATE_FILE), FILE).unwrap();
        let store = Arc::new(MemoryStore::new());
        let vault = Vault::in_store(store.clone());

        let first = load(&vault, dir.path(), None).environments;
        let dev = first.variables(Some("dev"));
        assert_eq!(dev["auth.token"], "abc");
        assert_eq!(dev["api_key"], "k-1");
        assert_eq!(dev["keyboard"], "qwerty");
        assert!(first.is_secret(Some("dev"), "auth.token"));
        assert!(!first.is_secret(Some("dev"), "keyboard"));
        let text = written(dir.path());
        // The values, quoted as JSON writes them: a random id can hold `abc` too.
        assert!(
            !text.contains("\"abc\"") && !text.contains("\"k-1\""),
            "{text}"
        );
        let ids = ids_in(&text);
        assert_eq!(ids.len(), 2);
        assert!(ids.iter().all(|id| store.get("vireo-chirp", id).is_some()));

        // A new run, with nothing in memory, reads the same environments.
        let next = Vault::in_store(store.clone());
        assert_eq!(load(&next, dir.path(), None).environments, first);

        // A variable deleted from the file is not kept any more.
        let (gone, kept): (Vec<_>, Vec<_>) =
            text.lines().partition(|line| line.contains("api_key"));
        let gone = ids_in(gone[0]).remove(0);
        std::fs::write(dir.path().join(PRIVATE_FILE), kept.join("\n") + "\n").unwrap();
        load(&next, dir.path(), None);
        assert_eq!(store.get("vireo-chirp", &gone), None);
        assert_eq!(
            ids.iter()
                .filter(|id| store.get("vireo-chirp", id).is_some())
                .count(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_that_is_a_link_is_neither_read_nor_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();
        let outside = dir.path().join("tool-settings.json");
        std::fs::write(&outside, FILE).unwrap();
        std::os::unix::fs::symlink(&outside, project.join(PRIVATE_FILE)).unwrap();
        let store = Arc::new(MemoryStore::new());
        let vault = Vault::in_store(store.clone());

        let loaded = load(&vault, &project, Some(&project));

        assert!(loaded.environments.is_empty());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), FILE);
        // Asked to keep a variable of it, nothing is written either.
        let defined = Definition {
            origin: Origin::Private,
            set: Some("dev".to_owned()),
        };
        assert!(!set_secret(&vault, &project, &defined, "host", true));
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), FILE);
    }

    #[test]
    fn only_the_private_file_is_ours_to_write() {
        assert!(is_ours_to_write(Origin::Private));
        assert!(!is_ours_to_write(Origin::Public));
    }

    #[test]
    fn the_shared_file_is_left_exactly_as_it_is_and_its_secrets_are_only_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PUBLIC_FILE), FILE).unwrap();
        let store = Arc::new(MemoryStore::new());
        let vault = Vault::in_store(store.clone());

        let loaded = load(&vault, dir.path(), None);

        // Not a byte of the shared file changed.
        let text = std::fs::read_to_string(dir.path().join(PUBLIC_FILE)).unwrap();
        assert_eq!(text, FILE);
        // The variables work as they are, and the ones that should not be there are named.
        let dev = loaded.environments.variables(Some("dev"));
        assert_eq!(dev["auth.token"], "abc");
        assert!(!loaded.environments.is_secret(Some("dev"), "auth.token"));
        assert_eq!(loaded.exposed, ["dev.api_key", "dev.auth.token"]);
    }

    #[test]
    fn a_secret_is_kept_when_it_is_in_the_private_file_and_reported_when_it_is_in_the_shared_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(PUBLIC_FILE),
            r#"{ "dev": { "host": "h", "password": "shared-pw" } }"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join(PRIVATE_FILE),
            r#"{ "dev": { "token": "private-tok" } }"#,
        )
        .unwrap();
        let vault = Vault::in_store(Arc::new(MemoryStore::new()));

        let loaded = load(&vault, dir.path(), None);

        assert_eq!(loaded.exposed, ["dev.password"]);
        let shared = std::fs::read_to_string(dir.path().join(PUBLIC_FILE)).unwrap();
        assert!(shared.contains("shared-pw"));
        let private = std::fs::read_to_string(dir.path().join(PRIVATE_FILE)).unwrap();
        assert!(!private.contains("private-tok"), "{private}");
        let dev = loaded.environments.variables(Some("dev"));
        assert_eq!(
            (dev["password"].as_str(), dev["token"].as_str()),
            ("shared-pw", "private-tok")
        );
    }

    #[test]
    fn a_variable_of_the_shared_file_cannot_be_made_a_secret() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PUBLIC_FILE), FILE).unwrap();
        let vault = Vault::in_store(Arc::new(MemoryStore::new()));
        let loaded = load(&vault, dir.path(), None).environments;
        let defined = loaded.definition(Some("dev"), "host").unwrap();
        assert_eq!(defined.origin, Origin::Public);

        assert!(!set_secret(&vault, dir.path(), &defined, "host", true));
        let text = std::fs::read_to_string(dir.path().join(PUBLIC_FILE)).unwrap();
        assert_eq!(text, FILE);
    }

    #[test]
    fn setting_a_secret_writes_the_file_and_reading_it_gives_the_value_back() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(PRIVATE_FILE), FILE).unwrap();
        let vault = Vault::in_store(Arc::new(MemoryStore::new()));
        let before = load(&vault, dir.path(), None).environments;

        let defined = before.definition(Some("dev"), "host").unwrap();
        assert!(set_secret(&vault, dir.path(), &defined, "host", true));
        let after = load(&vault, dir.path(), None).environments;
        assert!(after.is_secret(Some("dev"), "host"));
        assert_eq!(after.variables(Some("dev"))["host"], "http://localhost");
        assert!(!written(dir.path()).contains("localhost"));

        assert!(set_secret(&vault, dir.path(), &defined, "host", false));
        let back = load(&vault, dir.path(), None).environments;
        assert!(!back.is_secret(Some("dev"), "host"));
        assert_eq!(back.variables(Some("dev"))["host"], "http://localhost");
    }
}
