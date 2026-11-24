//! Finding a project's tasks: the ones in `.vireo/tasks.json`, and the ones
//! its manifests describe (Cargo, `package.json`, Makefile, justfile).
//!
//! [`detect`] reads files and runs `cargo metadata`, so it belongs on a
//! background thread; the parsers it uses are plain functions of text.

mod cargo;
mod host;
mod just;
mod make;
mod package;

use std::path::Path;

pub(crate) use cargo::{CrateTarget, TargetKind, read_targets};
pub(crate) use host::detect_on_host;

use super::{Group, MatcherKind, Source, Task, config};

/// The tasks of a project and what was wrong with the ones it wrote.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Detected {
    /// In listing order: the project's own, then by source.
    pub tasks: Vec<Task>,
    pub problems: Vec<String>,
}

/// What detection reads of a project's folder: its files, and what cargo says of it. The folder is
/// on this machine, or on another, whose files were read ahead.
pub(crate) trait Folder {
    /// Where the project is, as this machine knows it.
    fn root(&self) -> &Path;

    /// The text of the file `name`, which may be in a folder below, written with `/`.
    fn read(&self, name: &str) -> Option<String>;

    /// Whether there is a file `name`.
    fn is_file(&self, name: &str) -> bool;

    /// What `cargo metadata --no-deps` prints for the project, when cargo can say.
    fn cargo_metadata(&self) -> Option<String>;
}

/// A project folder on this machine.
pub(crate) struct Local<'a>(pub &'a Path);

impl Folder for Local<'_> {
    fn root(&self) -> &Path {
        self.0
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(name)).ok()
    }

    fn is_file(&self, name: &str) -> bool {
        self.0.join(name).is_file()
    }

    fn cargo_metadata(&self) -> Option<String> {
        cargo::read_metadata(self.0)
    }
}

/// Reads the tasks of the project at `root`. The manifests are only read
/// when `auto` is set; `.vireo/tasks.json` always is.
pub(crate) fn detect(root: &Path, auto: bool) -> Detected {
    detect_in(&Local(root), auto)
}

/// Reads the tasks of the project in `folder`; see [`detect`].
pub(crate) fn detect_in(folder: &dyn Folder, auto: bool) -> Detected {
    let root = folder.root();
    let mut detected = Detected::default();
    if let Some(text) = folder.read(&format!("{}/{}", config::DIR, config::FILE)) {
        let parsed = config::parse(&text, root);
        detected.tasks = parsed.tasks;
        detected.problems = parsed
            .problems
            .into_iter()
            .map(|problem| format!("{}/{}: {problem}", config::DIR, config::FILE))
            .collect();
    }
    if auto {
        detected.tasks.extend(cargo::detect(folder));
        detected.tasks.extend(package::detect(folder));
        detected.tasks.extend(make::detect(folder));
        detected.tasks.extend(just::detect(folder));
    }
    detected
}

/// Whether a file is one tasks are read from, so that saving it makes the
/// tasks stale.
pub(crate) fn is_manifest(path: &Path) -> bool {
    const NAMES: [&str; 11] = [
        "Cargo.toml",
        "package.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "package-lock.json",
        "Makefile",
        "makefile",
        "GNUmakefile",
        "justfile",
        "Justfile",
        ".justfile",
    ];
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    NAMES.contains(&name)
        || (name == config::FILE
            && path
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|dir| dir == config::DIR))
}

/// The first of `names` that is a file in `folder`, read.
fn read_first(folder: &dyn Folder, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| folder.read(name))
}

/// What the conventional names say: `build` and `test` are the tasks of their
/// groups that run without asking; others that start like them are in the
/// group.
fn conventional(name: &str) -> (Option<Group>, bool) {
    match name {
        "build" => (Some(Group::Build), true),
        "compile" | "bundle" | "release" | "dist" => (Some(Group::Build), false),
        "test" => (Some(Group::Test), true),
        _ if ["test:", "test-", "test_"]
            .iter()
            .any(|prefix| name.starts_with(prefix)) =>
        {
            (Some(Group::Test), false)
        }
        _ => (None, false),
    }
}

/// A task that runs `command args`.
fn task(source: Source, name: &str, command: &str, args: &[&str], matcher: MatcherKind) -> Task {
    let (group, default) = conventional(name);
    Task {
        source,
        name: name.to_owned(),
        command: command.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        cwd: None,
        env: Vec::new(),
        group,
        default,
        matcher,
    }
}

/// Makes the task called `name` the default of `group` when none is.
fn promote(tasks: &mut [Task], name: &str, group: Group) {
    if tasks
        .iter()
        .any(|task| task.group == Some(group) && task.default)
    {
        return;
    }
    if let Some(task) = tasks
        .iter_mut()
        .find(|task| task.name == name && task.group.is_none_or(|existing| existing == group))
    {
        task.group = Some(group);
        task.default = true;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    fn names(detected: &Detected) -> Vec<String> {
        detected.tasks.iter().map(Task::label).collect()
    }

    /// A folder whose files were read ahead, as those of a host are.
    struct Memory {
        root: PathBuf,
        files: Vec<(&'static str, &'static str)>,
        metadata: Option<&'static str>,
    }

    impl Folder for Memory {
        fn root(&self) -> &Path {
            &self.root
        }

        fn read(&self, name: &str) -> Option<String> {
            self.files
                .iter()
                .find(|(file, _)| *file == name)
                .map(|(_, text)| (*text).to_owned())
        }

        fn is_file(&self, name: &str) -> bool {
            self.read(name).is_some()
        }

        fn cargo_metadata(&self) -> Option<String> {
            self.metadata.map(str::to_owned)
        }
    }

    #[test]
    fn a_folder_that_is_not_on_this_disk_is_read_through_what_it_says_of_itself() {
        let folder = Memory {
            root: PathBuf::from("/host/proj"),
            files: vec![
                (
                    ".vireo/tasks.json",
                    r#"{ "tasks": [{ "name": "Docs", "command": "mdbook build", "cwd": "docs" }] }"#,
                ),
                ("Cargo.toml", ""),
                ("package.json", r#"{ "scripts": { "lint": "eslint ." } }"#),
                ("pnpm-lock.yaml", ""),
                ("justfile", "fmt:\n    echo\n"),
            ],
            metadata: Some(
                r#"{"packages":[{"name":"app","targets":[{"name":"app","kind":["bin"],"src_path":"/host/proj/src/main.rs"}]}]}"#,
            ),
        };

        let detected = detect_in(&folder, true);

        assert_eq!(
            names(&detected),
            [
                "project: Docs",
                "cargo: build",
                "cargo: check",
                "cargo: clippy",
                "cargo: test",
                "cargo: run",
                "pnpm: lint",
                "just: fmt",
            ]
        );
        // A task of the project is placed in the folder the project is in.
        assert_eq!(
            detected.tasks[0].cwd.as_deref(),
            Some(Path::new("/host/proj").join("docs").as_path())
        );
        assert_eq!(
            names(&detect_in(&folder, false)),
            ["project: Docs"],
            "the manifests are only read when asked"
        );
    }

    #[test]
    fn cargo_that_cannot_say_leaves_the_binaries_out() {
        let folder = Memory {
            root: PathBuf::from("/host/proj"),
            files: vec![("Cargo.toml", "")],
            metadata: None,
        };
        assert_eq!(
            names(&detect_in(&folder, true)),
            [
                "cargo: build",
                "cargo: check",
                "cargo: clippy",
                "cargo: test"
            ]
        );
    }

    #[test]
    fn an_empty_folder_has_no_tasks() {
        let dir = tempfile::tempdir().expect("tempdir");

        assert_eq!(detect(dir.path(), true), Detected::default());
    }

    #[test]
    fn the_projects_tasks_come_first_then_each_source_in_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            dir.path(),
            ".vireo/tasks.json",
            r#"{ "tasks": [{ "name": "Docs", "command": "mdbook build" }] }"#,
        );
        write(
            dir.path(),
            "package.json",
            r#"{ "scripts": { "lint": "eslint ." } }"#,
        );
        write(dir.path(), "Makefile", "all:\n\techo\n");
        write(dir.path(), "justfile", "fmt:\n    echo\n");

        let detected = detect(dir.path(), true);

        assert_eq!(
            names(&detected),
            ["project: Docs", "npm: lint", "make: all", "just: fmt"]
        );
        assert_eq!(detected.problems, Vec::<String>::new());
    }

    #[test]
    fn without_auto_detection_only_the_projects_tasks_are_read() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            dir.path(),
            ".vireo/tasks.json",
            r#"{ "tasks": [{ "name": "Docs", "command": "mdbook build" }] }"#,
        );
        write(
            dir.path(),
            "package.json",
            r#"{ "scripts": { "lint": "eslint ." } }"#,
        );

        assert_eq!(names(&detect(dir.path(), false)), ["project: Docs"]);
    }

    #[test]
    fn mistakes_in_the_projects_file_are_named_with_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            dir.path(),
            ".vireo/tasks.json",
            r#"{ "tasks": [{ "name": "Docs" }] }"#,
        );

        let detected = detect(dir.path(), true);

        assert_eq!(detected.tasks, []);
        assert_eq!(detected.problems.len(), 1);
        assert!(detected.problems[0].starts_with(".vireo/tasks.json: \"Docs\": "));
    }

    #[test]
    fn a_rust_project_is_asked_through_cargo() {
        // This crate is one; `cargo metadata` needs no network for it.
        let detected = detect(Path::new(env!("CARGO_MANIFEST_DIR")), true);

        let labels = names(&detected);
        for expected in [
            "cargo: build",
            "cargo: check",
            "cargo: clippy",
            "cargo: test",
        ] {
            assert!(labels.contains(&expected.to_owned()), "{labels:?}");
        }
    }

    #[test]
    fn manifests_and_the_tasks_file_are_what_tasks_are_read_from() {
        for path in [
            "Cargo.toml",
            "crates/a/package.json",
            "Makefile",
            "src/.justfile",
            "yarn.lock",
            ".vireo/tasks.json",
        ] {
            assert!(is_manifest(Path::new(path)), "{path}");
        }
        for path in [
            "src/main.rs",
            "tasks.json",
            "other/tasks.json",
            "Cargo.lock",
            "",
        ] {
            assert!(!is_manifest(Path::new(path)), "{path}");
        }
    }

    #[test]
    fn conventional_names_pick_the_groups_and_defaults() {
        assert_eq!(conventional("build"), (Some(Group::Build), true));
        assert_eq!(conventional("bundle"), (Some(Group::Build), false));
        assert_eq!(conventional("test"), (Some(Group::Test), true));
        assert_eq!(conventional("test:unit"), (Some(Group::Test), false));
        assert_eq!(conventional("testing"), (None, false));
        assert_eq!(conventional("lint"), (None, false));
    }

    #[test]
    fn a_fallback_becomes_the_default_only_when_there_is_none() {
        let tasks = || {
            vec![
                task(Source::Make, "all", "make", &["all"], MatcherKind::Auto),
                task(Source::Make, "build", "make", &["build"], MatcherKind::Auto),
            ]
        };

        let mut with_build = tasks();
        promote(&mut with_build, "all", Group::Build);
        assert!(!with_build[0].default && with_build[1].default);

        let mut without = tasks();
        without.remove(1);
        promote(&mut without, "all", Group::Build);
        assert!(without[0].default);
        assert_eq!(without[0].group, Some(Group::Build));
    }
}
