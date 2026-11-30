//! A folder on another machine: its files are read and listed through its own file system, never
//! through the disk of this computer.

#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::FutureExt as _;
use futures::future::{BoxFuture, ready};
use support::{command_manifest, host, make};
use tempfile::TempDir;
use vireo_extensions::{CommandContext, Folder, Limits};
use vireo_fs::{DirEntry, FileKind, Fs, Metadata};

const ID: &str = "acme.remote";

/// Where the machine's files appear in Vireo, which no disk here has.
fn root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"\\vireo-ssh\box\")
    } else {
        PathBuf::from("/vireo-ssh/box")
    }
}

/// A machine whose files are all in memory.
struct Machine(BTreeMap<PathBuf, Vec<u8>>);

impl Machine {
    fn new(files: &[(&str, &str)]) -> Self {
        Self(
            files
                .iter()
                .map(|(path, text)| (root().join(path), text.as_bytes().to_vec()))
                .collect(),
        )
    }
}

fn missing<T>() -> BoxFuture<'static, io::Result<T>>
where
    T: Send + 'static,
{
    ready(Err(io::ErrorKind::NotFound.into())).boxed()
}

impl Fs for Machine {
    fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
        match self.0.get(path) {
            Some(bytes) => ready(Ok(bytes.clone())).boxed(),
            None => missing(),
        }
    }

    fn write(&self, _: &Path, _: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
        missing()
    }

    fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>> {
        let mut entries: BTreeMap<String, DirEntry> = BTreeMap::new();
        for file in self.0.keys() {
            let Ok(below) = file.strip_prefix(path) else {
                continue;
            };
            let mut parts = below.components();
            let Some(first) = parts.next() else {
                continue;
            };
            let name = first.as_os_str().to_string_lossy().into_owned();
            let kind = if parts.next().is_some() {
                FileKind::Dir
            } else {
                FileKind::File
            };
            entries.insert(
                name.clone(),
                DirEntry {
                    path: path.join(&name),
                    name,
                    kind,
                },
            );
        }
        ready(Ok(entries.into_values().collect())).boxed()
    }

    fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
        let file = |len| Metadata {
            kind: FileKind::File,
            len,
            modified: None,
            readonly: false,
        };
        match self.0.get(path) {
            Some(bytes) => ready(Ok(file(bytes.len() as u64))).boxed(),
            None => missing(),
        }
    }

    fn create_dir(&self, _: &Path) -> BoxFuture<'static, io::Result<()>> {
        missing()
    }

    fn remove(&self, _: &Path) -> BoxFuture<'static, io::Result<()>> {
        missing()
    }

    fn rename(&self, _: &Path, _: &Path) -> BoxFuture<'static, io::Result<()>> {
        missing()
    }

    fn is_local(&self) -> bool {
        false
    }
}

/// Runs `script` as the extension's command with the machine's folder open, and returns the
/// messages it shows.
fn run(machine: Machine, script: &str, messages: usize) -> Vec<String> {
    let dir = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    host.set_folders(vec![Folder {
        root: root(),
        fs: Arc::new(machine),
    }]);
    let extension = make(
        dir.path(),
        ID,
        &command_manifest(ID, "run"),
        &format!("vireo.commands.register('acme.remote.run', function() {script} end)"),
    );
    host.register(std::slice::from_ref(&extension));
    host.run_command("acme.remote.run", CommandContext::default())
        .unwrap();
    let shown = collector.wait_messages(messages);
    host.deactivate_all();
    shown
}

#[test]
fn files_are_read_from_the_machine_by_a_relative_or_an_absolute_path() {
    let machine = Machine::new(&[("src/main.rs", "fn main() {}")]);
    let absolute = root().join("src").join("main.rs");
    let shown = run(
        machine,
        &format!(
            "vireo.workspace.read_file('src/main.rs', function(text) vireo.window.show_message('relative ' .. tostring(text)) end)
             vireo.workspace.read_file([==[{}]==], function(text) vireo.window.show_message('absolute ' .. tostring(text)) end)
             vireo.workspace.read_file('src/missing.rs', function(text, err) vireo.window.show_message('missing ' .. tostring(text == nil and err ~= nil)) end)",
            absolute.display()
        ),
        3,
    );
    assert!(
        shown.contains(&"relative fn main() {}".to_owned()),
        "{shown:?}"
    );
    assert!(
        shown.contains(&"absolute fn main() {}".to_owned()),
        "{shown:?}"
    );
    assert!(shown.contains(&"missing true".to_owned()), "{shown:?}");
}

#[test]
fn a_path_cannot_climb_out_of_the_folder_it_starts_in() {
    let machine = Machine::new(&[("src/main.rs", "x"), ("secret.txt", "s")]);
    let shown = run(
        machine,
        "vireo.workspace.read_file('src/../../secret.txt', function(text, err) vireo.window.show_message(tostring(text) .. '|' .. tostring(err)) end)",
        1,
    );
    assert!(shown[0].starts_with("nil|"), "{shown:?}");
    assert!(shown[0].contains("leaves the folder"), "{shown:?}");
}

#[test]
fn files_are_found_by_their_path_in_the_folder_without_hidden_or_ignored_ones() {
    let machine = Machine::new(&[
        (".gitignore", "target/\n"),
        ("src/main.rs", ""),
        ("src/lib.rs", ""),
        ("src/deep/mod.rs", ""),
        ("src/notes.txt", ""),
        ("target/out.rs", ""),
        (".hidden/x.rs", ""),
    ]);
    let prefix = format!("{}", root().display());
    let shown = run(
        machine,
        "vireo.workspace.find_files('**/*.rs', function(paths) table.sort(paths); vireo.window.show_message(table.concat(paths, ';')) end)",
        1,
    );
    let found: Vec<String> = shown[0]
        .split(';')
        .map(|path| {
            path.strip_prefix(&prefix)
                .unwrap_or(path)
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_owned()
        })
        .collect();
    assert_eq!(found, ["src/deep/mod.rs", "src/lib.rs", "src/main.rs"]);
}
