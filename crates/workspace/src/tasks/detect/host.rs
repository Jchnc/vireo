//! The tasks of a project on a host.
//!
//! The files detection looks at are read ahead through the host's file system, and cargo is
//! asked there, so that what is left of detection is the same reading of plain text as for a
//! folder of this machine.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::future::join_all;
use vireo_remote::RemoteFs;

use super::{Detected, Folder, detect_in};
use crate::tasks::config;

/// How long `cargo metadata` may take on the host before the binaries are left out.
const METADATA_LIMIT: Duration = Duration::from_secs(15);

/// The files of a project's folder that tasks are found in, and the lock files whose presence
/// says which package manager it uses.
const FILES: [&str; 12] = [
    "Cargo.toml",
    "package.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "Makefile",
    "makefile",
    "GNUmakefile",
    "justfile",
    "Justfile",
    ".justfile",
];

/// Reads the tasks of the project at `root`, a folder of the host of `host`; see
/// [`detect`](super::detect). Blocks while cargo runs, which it does only for a `trusted`
/// folder, so call it off the interface thread.
pub(crate) async fn detect_on_host(
    host: &RemoteFs,
    root: &Path,
    auto: bool,
    trusted: bool,
) -> Detected {
    let folder = HostFolder::read(host, root, trusted).await;
    detect_in(&folder, auto)
}

/// A project folder on a host, as far as detection looks at it.
struct HostFolder {
    root: PathBuf,
    /// The files that exist, by their name from the project's folder, with their text.
    files: HashMap<String, String>,
    metadata: Option<String>,
}

impl HostFolder {
    async fn read(host: &RemoteFs, root: &Path, may_run: bool) -> Self {
        use vireo_fs::Fs as _;
        // Where the project writes its own tasks, and the others.
        let names = std::iter::once(format!("{}/{}", config::DIR, config::FILE))
            .chain(FILES.map(String::from));
        // Each read is a request to the host, so they are made together.
        let reading = names.map(|name| {
            let path = name
                .split('/')
                .fold(root.to_path_buf(), |dir, part| dir.join(part));
            let read = host.read(&path);
            async move { Some((name, String::from_utf8(read.await.ok()?).ok()?)) }
        });
        let files: HashMap<String, String> =
            join_all(reading).await.into_iter().flatten().collect();
        // Nothing is run on a host that only transfers files, nor for a folder that is not
        // trusted, so their binaries are not listed.
        let can_run = may_run && host.session().allows_exec();
        let metadata = match (files.contains_key("Cargo.toml"), host.to_remote(root)) {
            (true, Some(directory)) if can_run => Self::ask_cargo(host, &directory),
            _ => None,
        };
        Self {
            root: root.to_path_buf(),
            files,
            metadata,
        }
    }

    /// What `cargo metadata` prints for the project in `directory`, a path of the host.
    fn ask_cargo(host: &RemoteFs, directory: &str) -> Option<String> {
        let collected = host
            .session()
            .spawn_in(
                directory,
                &[],
                Some("cargo metadata --no-deps --offline --format-version 1"),
                None,
            )
            .run_within(b"", METADATA_LIMIT)?;
        (collected.status == Some(0)).then(|| collected.stdout_text())
    }
}

impl Folder for HostFolder {
    fn root(&self) -> &Path {
        &self.root
    }

    fn read(&self, name: &str) -> Option<String> {
        self.files.get(name).cloned()
    }

    fn is_file(&self, name: &str) -> bool {
        self.files.contains_key(name)
    }

    fn cargo_metadata(&self) -> Option<String> {
        self.metadata.clone()
    }
}
