//! A folder on another machine: its files are read and listed through its own file system, never
//! through the disk of this computer.

#![allow(clippy::unwrap_used)]

mod support;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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

/// Where files of the machine that are not in the folder are, which a link can lead to.
fn elsewhere() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"\vireo-sshother\")
    } else {
        PathBuf::from("/vireo-ssh/other")
    }
}

/// A machine whose files are all in memory, and the links in it, as (link, where it leads).
struct Machine(BTreeMap<PathBuf, Vec<u8>>, Vec<(PathBuf, PathBuf)>);

impl Machine {
    fn new(files: &[(&str, &str)]) -> Self {
        Self(
            files
                .iter()
                .map(|(path, text)| (root().join(path), text.as_bytes().to_vec()))
                .collect(),
            Vec::new(),
        )
    }

    /// A file outside the folder.
    fn with_file_elsewhere(mut self, name: &str, text: &str) -> Self {
        self.0
            .insert(elsewhere().join(name), text.as_bytes().to_vec());
        self
    }

    /// A link in the folder that leads to the place outside it.
    fn with_link_out(mut self, name: &str) -> Self {
        self.1.push((root().join(name), elsewhere()));
        self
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

    fn canonicalize(&self, path: &Path) -> BoxFuture<'static, io::Result<PathBuf>> {
        let resolved = self
            .1
            .iter()
            .find_map(|(link, target)| Some(target.join(path.strip_prefix(link).ok()?)))
            .unwrap_or_else(|| path.to_owned());
        if self.0.keys().any(|file| file.starts_with(&resolved)) {
            ready(Ok(resolved)).boxed()
        } else {
            missing()
        }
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
fn a_link_in_the_folder_cannot_lead_out_of_it() {
    let machine = Machine::new(&[("src/main.rs", "x")])
        .with_file_elsewhere("secret.txt", "s")
        .with_link_out("link");
    let shown = run(
        machine,
        "vireo.workspace.read_file('link/secret.txt', function(text, err) vireo.window.show_message(tostring(text) .. '|' .. tostring(err)) end)
         vireo.workspace.read_file('src/main.rs', function(text) vireo.window.show_message('inside ' .. tostring(text)) end)",
        2,
    );
    assert!(shown.contains(&"inside x".to_owned()), "{shown:?}");
    let refused = shown.iter().find(|line| line.starts_with("nil|")).unwrap();
    assert!(refused.contains("leaves the folder"), "{refused}");
}

#[test]
fn a_machine_that_cannot_resolve_links_gets_no_path_past_the_check() {
    struct Blind(Machine);
    impl Fs for Blind {
        fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
            self.0.read(path)
        }
        fn write(&self, path: &Path, contents: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
            self.0.write(path, contents)
        }
        fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>> {
            self.0.read_dir(path)
        }
        fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
            self.0.metadata(path)
        }
        fn create_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
            self.0.create_dir(path)
        }
        fn remove(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
            self.0.remove(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> BoxFuture<'static, io::Result<()>> {
            self.0.rename(from, to)
        }
        fn is_local(&self) -> bool {
            false
        }
    }
    let dir = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    host.set_folders(vec![Folder {
        root: root(),
        fs: Arc::new(Blind(Machine::new(&[("a.txt", "a")]))),
    }]);
    let extension = make(
        dir.path(),
        ID,
        &command_manifest(ID, "run"),
        "vireo.commands.register('acme.remote.run', function() vireo.workspace.read_file('a.txt', function(text, err) vireo.window.show_message(tostring(text) .. '|' .. tostring(err)) end) end)",
    );
    host.register(std::slice::from_ref(&extension));
    host.run_command("acme.remote.run", CommandContext::default())
        .unwrap();
    let shown = collector.wait_messages(1);
    assert!(
        shown[0].starts_with("nil|") && shown[0].contains("could not be checked"),
        "{shown:?}"
    );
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

/// A machine that remembers what it was asked to list and read.
struct Watched {
    machine: Machine,
    listed: Arc<Mutex<Vec<PathBuf>>>,
    read: Arc<Mutex<Vec<PathBuf>>>,
}

impl Fs for Watched {
    fn read(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<u8>>> {
        self.read.lock().unwrap().push(path.to_owned());
        self.machine.read(path)
    }

    fn write(&self, path: &Path, contents: Vec<u8>) -> BoxFuture<'static, io::Result<()>> {
        self.machine.write(path, contents)
    }

    fn read_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<Vec<DirEntry>>> {
        self.listed.lock().unwrap().push(path.to_owned());
        self.machine.read_dir(path)
    }

    fn metadata(&self, path: &Path) -> BoxFuture<'static, io::Result<Metadata>> {
        self.machine.metadata(path)
    }

    fn create_dir(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
        self.machine.create_dir(path)
    }

    fn remove(&self, path: &Path) -> BoxFuture<'static, io::Result<()>> {
        self.machine.remove(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> BoxFuture<'static, io::Result<()>> {
        self.machine.rename(from, to)
    }

    fn canonicalize(&self, path: &Path) -> BoxFuture<'static, io::Result<PathBuf>> {
        self.machine.canonicalize(path)
    }

    fn is_local(&self) -> bool {
        false
    }
}

fn found_in(fs: Arc<dyn Fs>) -> Vec<String> {
    let dir = TempDir::new().unwrap();
    let (host, collector) = host(Limits::default());
    host.set_folders(vec![Folder { root: root(), fs }]);
    let extension = make(
        dir.path(),
        ID,
        &command_manifest(ID, "run"),
        "vireo.commands.register('acme.remote.run', function() vireo.workspace.find_files('**/*.rs', function(paths) table.sort(paths); vireo.window.show_message(table.concat(paths, ';')) end) end)",
    );
    host.register(std::slice::from_ref(&extension));
    host.run_command("acme.remote.run", CommandContext::default())
        .unwrap();
    let shown = collector.wait_messages(1);
    host.deactivate_all();
    let prefix = root().display().to_string();
    shown[0]
        .split(';')
        .filter(|path| !path.is_empty())
        .map(|path| {
            path.strip_prefix(&prefix)
                .unwrap_or(path)
                .replace('\\', "/")
                .trim_start_matches('/')
                .to_owned()
        })
        .collect()
}

#[test]
fn a_gitignore_in_a_folder_below_the_top_applies_there_and_the_nearest_wins() {
    let machine = Machine::new(&[
        (
            ".gitignore",
            "target/
*.log.rs
",
        ),
        ("src/main.rs", ""),
        ("src/x.log.rs", ""),
        (
            "crates/a/.gitignore",
            "*.gen.rs
!keep.log.rs
/private/
",
        ),
        ("crates/a/lib.rs", ""),
        ("crates/a/out.gen.rs", ""),
        ("crates/a/keep.log.rs", ""),
        ("crates/a/private/secret.rs", ""),
        ("crates/b/out.gen.rs", ""),
        ("crates/b/private/open.rs", ""),
        ("target/out.rs", ""),
    ]);
    let found = found_in(Arc::new(machine));
    assert_eq!(
        found,
        [
            "crates/a/keep.log.rs",
            "crates/a/lib.rs",
            "crates/b/out.gen.rs",
            "crates/b/private/open.rs",
            "src/main.rs",
        ]
    );
}

#[test]
fn each_folder_is_listed_once_and_only_the_gitignore_files_that_exist_are_read() {
    let machine = Machine::new(&[
        (
            ".gitignore",
            "target/
",
        ),
        ("src/main.rs", ""),
        ("src/deep/mod.rs", ""),
        (
            "crates/a/.gitignore",
            "*.gen.rs
",
        ),
        ("crates/a/lib.rs", ""),
        ("target/out.rs", ""),
    ]);
    let (listed, read) = (Arc::default(), Arc::default());
    let watched = Watched {
        machine,
        listed: Arc::clone(&listed),
        read: Arc::clone(&read),
    };
    found_in(Arc::new(watched));
    let relative = |paths: &Arc<Mutex<Vec<PathBuf>>>| {
        let mut shown: Vec<String> = paths
            .lock()
            .unwrap()
            .iter()
            .map(|path| {
                path.strip_prefix(root())
                    .unwrap()
                    .display()
                    .to_string()
                    .replace('\\', "/")
            })
            .collect();
        shown.sort();
        shown
    };
    // `target` is ignored, so it is not even listed.
    assert_eq!(
        relative(&listed),
        ["", "crates", "crates/a", "src", "src/deep"]
    );
    assert_eq!(relative(&read), [".gitignore", "crates/a/.gitignore"]);
}
