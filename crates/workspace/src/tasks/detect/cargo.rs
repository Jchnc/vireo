//! Cargo projects: the commands every one has, and a `run` for each binary,
//! which `cargo metadata` lists.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::super::{Group, MatcherKind, Source, Task};
use super::task;

/// How long `cargo metadata` may take before the binaries are left out.
const METADATA_LIMIT: Duration = Duration::from_secs(10);

/// `CREATE_NO_WINDOW`: keeps a console from flashing.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A binary target of a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bin {
    pub package: String,
    pub name: String,
}

#[derive(Deserialize)]
struct Metadata {
    #[serde(default)]
    packages: Vec<Package>,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    #[serde(default)]
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    #[serde(default)]
    kind: Vec<String>,
    #[serde(default)]
    src_path: String,
}

/// What a Cargo target builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetKind {
    Lib,
    Bin,
    Example,
    Test,
    /// Benchmarks and build scripts, which nothing here runs.
    Other,
}

/// A target of a package, with the file its crate starts in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CrateTarget {
    pub package: String,
    pub name: String,
    pub kind: TargetKind,
    /// The root file, with `/` separators.
    pub root_file: String,
}

/// The tasks of the Cargo project at `root`; none without a `Cargo.toml`.
pub(super) fn detect(root: &Path) -> Vec<Task> {
    if !root.join("Cargo.toml").is_file() {
        return Vec::new();
    }
    tasks(&read_bins(root))
}

/// The commands every Cargo project has, and a `run` for each binary.
pub(super) fn tasks(bins: &[Bin]) -> Vec<Task> {
    let cargo =
        |name: &str, args: &[&str]| task(Source::Cargo, name, "cargo", args, MatcherKind::Rustc);
    let mut tasks = vec![
        cargo("build", &["build"]),
        cargo("check", &["check"]),
        cargo("clippy", &["clippy"]),
        cargo("test", &["test"]),
    ];
    // `check` and `clippy` build too, but are not what a build key means.
    for name in ["check", "clippy"] {
        if let Some(task) = tasks.iter_mut().find(|task| task.name == name) {
            task.group = Some(Group::Build);
        }
    }
    let mut packages: Vec<&str> = bins.iter().map(|bin| bin.package.as_str()).collect();
    packages.sort_unstable();
    packages.dedup();
    // A lone binary is the one `cargo run` runs; with more, each is named.
    let several = bins.len() > 1;
    for bin in bins {
        let mut args = vec!["run"];
        if several {
            if packages.len() > 1 {
                args.extend(["-p", &bin.package]);
            }
            args.extend(["--bin", &bin.name]);
        }
        let name = if several {
            format!("run {}", bin.name)
        } else {
            "run".to_owned()
        };
        tasks.push(cargo(&name, &args));
    }
    tasks
}

/// The binaries listed in the output of `cargo metadata --no-deps`.
pub(super) fn bins_from_metadata(json: &str) -> Vec<Bin> {
    let Ok(metadata) = serde_json::from_str::<Metadata>(json) else {
        return Vec::new();
    };
    metadata
        .packages
        .into_iter()
        .flat_map(|package| {
            package
                .targets
                .into_iter()
                .filter(|target| target.kind.iter().any(|kind| kind == "bin"))
                .map(move |target| Bin {
                    package: package.name.clone(),
                    name: target.name,
                })
        })
        .collect()
}

/// The targets listed in the output of `cargo metadata --no-deps`.
pub(crate) fn targets_from_metadata(json: &str) -> Vec<CrateTarget> {
    let Ok(metadata) = serde_json::from_str::<Metadata>(json) else {
        return Vec::new();
    };
    metadata
        .packages
        .into_iter()
        .flat_map(|package| {
            package.targets.into_iter().map(move |target| CrateTarget {
                package: package.name.clone(),
                kind: kind_of(&target.kind),
                name: target.name,
                root_file: target.src_path.replace('\\', "/"),
            })
        })
        .collect()
}

fn kind_of(kinds: &[String]) -> TargetKind {
    let is = |name: &str| kinds.iter().any(|kind| kind == name);
    if is("bin") {
        TargetKind::Bin
    } else if is("example") {
        TargetKind::Example
    } else if is("test") {
        TargetKind::Test
    } else if ["lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"]
        .iter()
        .any(|name| is(name))
    {
        TargetKind::Lib
    } else {
        TargetKind::Other
    }
}

/// The targets of the Cargo project at `root`; none when cargo cannot say.
pub(crate) fn read_targets(root: &Path) -> Vec<CrateTarget> {
    read_metadata(root)
        .map(|json| targets_from_metadata(&json))
        .unwrap_or_default()
}

/// Asks cargo for the binaries of the project, offline and without
/// resolving dependencies. Cargo missing, failing or slow gives none.
fn read_bins(root: &Path) -> Vec<Bin> {
    read_metadata(root)
        .map(|json| bins_from_metadata(&json))
        .unwrap_or_default()
}

/// What `cargo metadata --no-deps` prints for the project at `root`.
fn read_metadata(root: &Path) -> Option<String> {
    let mut command = Command::new("cargo");
    command
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // Read while waiting: a long answer would fill the pipe and stall cargo.
    let reader = std::thread::spawn(move || {
        let mut json = String::new();
        stdout.read_to_string(&mut json).ok().map(|_| json)
    });
    let started = Instant::now();
    let finished = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if started.elapsed() < METADATA_LIMIT => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    reader.join().ok().flatten().filter(|_| finished)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bin(package: &str, name: &str) -> Bin {
        Bin {
            package: package.to_owned(),
            name: name.to_owned(),
        }
    }

    fn lines(bins: &[Bin]) -> Vec<(String, String, Option<Group>, bool)> {
        tasks(bins)
            .iter()
            .map(|task| {
                (
                    task.label(),
                    task.command_line(vireo_terminal::ShellKind::Posix),
                    task.group,
                    task.default,
                )
            })
            .collect()
    }

    #[test]
    fn every_project_can_build_check_lint_and_test() {
        let lines = lines(&[]);

        assert_eq!(
            lines,
            [
                (
                    "cargo: build".to_owned(),
                    "cargo build".to_owned(),
                    Some(Group::Build),
                    true
                ),
                (
                    "cargo: check".to_owned(),
                    "cargo check".to_owned(),
                    Some(Group::Build),
                    false
                ),
                (
                    "cargo: clippy".to_owned(),
                    "cargo clippy".to_owned(),
                    Some(Group::Build),
                    false
                ),
                (
                    "cargo: test".to_owned(),
                    "cargo test".to_owned(),
                    Some(Group::Test),
                    true
                ),
            ]
        );
    }

    #[test]
    fn a_single_binary_is_run_without_naming_it() {
        let lines = lines(&[bin("app", "app")]);

        assert_eq!(lines[4].0, "cargo: run");
        assert_eq!(lines[4].1, "cargo run");
        assert_eq!(lines[4].2, None);
    }

    #[test]
    fn several_binaries_are_run_by_name() {
        let lines = lines(&[bin("app", "app"), bin("app", "tool")]);

        assert_eq!(lines[4].0, "cargo: run app");
        assert_eq!(lines[4].1, "cargo run --bin app");
        assert_eq!(lines[5].0, "cargo: run tool");
        assert_eq!(lines[5].1, "cargo run --bin tool");
    }

    #[test]
    fn a_workspace_runs_a_binary_through_its_package() {
        let lines = lines(&[bin("cli", "cli"), bin("server", "serve")]);

        assert_eq!(lines[4].1, "cargo run -p cli --bin cli");
        assert_eq!(lines[5].1, "cargo run -p server --bin serve");
    }

    #[test]
    fn the_only_binary_of_a_workspace_needs_no_name_either() {
        let lines = lines(&[bin("cli", "cli")]);

        assert_eq!(lines[4].1, "cargo run");
    }

    #[test]
    fn binaries_are_read_from_what_cargo_metadata_prints() {
        let bins = bins_from_metadata(include_str!("../fixtures/cargo_metadata.json"));

        assert_eq!(bins, [bin("fx", "fx"), bin("fx", "tool")]);
    }

    #[test]
    fn targets_come_with_their_kind_and_root_file() {
        let targets = targets_from_metadata(include_str!("../fixtures/cargo_metadata.json"));

        let described: Vec<_> = targets
            .iter()
            .map(|target| (target.name.as_str(), target.kind, target.root_file.as_str()))
            .collect();
        assert_eq!(
            described,
            [
                ("fx", TargetKind::Lib, "C:/proj/fx/src/lib.rs"),
                ("fx", TargetKind::Bin, "C:/proj/fx/src/main.rs"),
                ("tool", TargetKind::Bin, "C:/proj/fx/src/bin/tool.rs"),
            ]
        );
        assert!(targets.iter().all(|target| target.package == "fx"));
    }

    #[test]
    fn kinds_of_targets_are_told_apart() {
        let kinds = |names: &[&str]| {
            kind_of(
                &names
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>(),
            )
        };

        assert_eq!(kinds(&["proc-macro"]), TargetKind::Lib);
        assert_eq!(kinds(&["cdylib", "rlib"]), TargetKind::Lib);
        assert_eq!(kinds(&["example"]), TargetKind::Example);
        assert_eq!(kinds(&["test"]), TargetKind::Test);
        assert_eq!(kinds(&["bench"]), TargetKind::Other);
        assert_eq!(kinds(&["custom-build"]), TargetKind::Other);
    }

    #[test]
    fn unreadable_metadata_has_no_binaries() {
        assert_eq!(bins_from_metadata(""), []);
        assert_eq!(bins_from_metadata("{\"packages\": 3}"), []);
        assert_eq!(bins_from_metadata("{}"), []);
    }
}
