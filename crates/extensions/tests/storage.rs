//! `vireo.storage`: what a script keeps between runs.

#![allow(clippy::unwrap_used)]

mod support;

use std::path::{Path, PathBuf};

use support::{command_manifest, host, make};
use tempfile::TempDir;
use vireo_extensions::{CommandContext, Limits};

const ID: &str = "acme.keeper";

/// Runs `script` as the extension's command in a host that stores into `store`, with `folder`
/// open, and returns the message it shows; the host is stopped afterwards, which writes
/// what was stored.
fn run(store: &Path, folder: Option<&Path>, script: &str) -> String {
    let root = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    host.set_storage_dir(store.to_owned());
    host.set_folders(folder.map(Path::to_path_buf).into_iter().collect());
    let extension = make(
        root.path(),
        ID,
        &command_manifest(ID, "run"),
        &format!("vireo.commands.register('acme.keeper.run', function() {script} end)"),
    );
    host.register(std::slice::from_ref(&extension));
    host.run_command("acme.keeper.run", CommandContext::default())
        .unwrap();
    let message = collector.wait_messages(1).remove(0);
    host.deactivate_all();
    message
}

#[test]
fn what_a_script_stores_is_there_after_a_restart() {
    let store = TempDir::new().unwrap();
    run(
        store.path(),
        None,
        "vireo.storage.set('pins', { 'a.rs', 'b.rs' }); vireo.storage.set('n', 3); \
         vireo.storage.set('opts', { wrap = true, name = 'x' }); vireo.window.show_message('ok')",
    );
    let read = run(
        store.path(),
        None,
        "local p = vireo.storage.get('pins'); local o = vireo.storage.get('opts'); \
         vireo.window.show_message(table.concat(p, ',') .. ' ' .. vireo.storage.get('n') .. ' ' .. tostring(o.wrap) .. o.name .. ' ' .. tostring(vireo.storage.get('nothing')))",
    );
    assert_eq!(read, "a.rs,b.rs 3 truex nil");
}

#[test]
fn a_workspace_keeps_its_own_values_and_the_global_scope_is_shared() {
    let store = TempDir::new().unwrap();
    let (a, b): (PathBuf, PathBuf) = ("/work/a".into(), "/work/b".into());
    run(
        store.path(),
        Some(&a),
        "vireo.storage.set('k', 'in a', 'workspace'); vireo.storage.set('k', 'everywhere'); vireo.window.show_message('ok')",
    );
    let script = "vireo.window.show_message(tostring(vireo.storage.get('k', 'workspace')) .. '/' .. vireo.storage.get('k'))";
    assert_eq!(run(store.path(), Some(&a), script), "in a/everywhere");
    assert_eq!(run(store.path(), Some(&b), script), "nil/everywhere");
}

#[test]
fn setting_nil_removes_and_mistakes_are_errors_in_the_scripts_words() {
    let store = TempDir::new().unwrap();
    let message = run(
        store.path(),
        None,
        "vireo.storage.set('k', 1); vireo.storage.set('k', nil); \
         local ok, err = pcall(vireo.storage.set, 'f', function() end); \
         local ok2, err2 = pcall(vireo.storage.set, 'k', 1, 'workspace'); \
         local ok3, err3 = pcall(vireo.storage.get, 'k', 'sideways'); \
         vireo.window.show_message(tostring(vireo.storage.get('k')) .. '|' .. tostring(err) .. '|' .. tostring(err2) .. '|' .. tostring(err3))",
    );
    assert!(message.starts_with("nil|"), "{message}");
    assert!(message.contains("cannot be stored"), "{message}");
    assert!(message.contains("no folder is open"), "{message}");
    assert!(message.contains("scope `sideways`"), "{message}");
}
