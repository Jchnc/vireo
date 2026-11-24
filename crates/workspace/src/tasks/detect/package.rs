//! The scripts of a `package.json`, run with the project's package manager.

use super::super::{MatcherKind, Source, Task};
use super::{Folder, task};

/// Lock files, and the manager each one belongs to.
const LOCK_FILES: [(&str, Source); 4] = [
    ("pnpm-lock.yaml", Source::Pnpm),
    ("yarn.lock", Source::Yarn),
    ("package-lock.json", Source::Npm),
    ("npm-shrinkwrap.json", Source::Npm),
];

/// The tasks of the `package.json` in `root`, if it has one.
pub(super) fn detect(folder: &dyn Folder) -> Vec<Task> {
    let Some(text) = folder.read("package.json") else {
        return Vec::new();
    };
    let manager = manager(&text, |name| folder.is_file(name));
    tasks(&text, manager)
}

/// The package manager the project uses: the one `packageManager` names,
/// else the one whose lock file is there, else npm.
pub(super) fn manager(package_json: &str, has_file: impl Fn(&str) -> bool) -> Source {
    let named = serde_json::from_str::<serde_json::Value>(package_json)
        .ok()
        .and_then(|json| {
            json.get("packageManager")?
                .as_str()
                .map(|name| name.split('@').next().unwrap_or_default().to_owned())
        });
    match named.as_deref() {
        Some("pnpm") => Source::Pnpm,
        Some("yarn") => Source::Yarn,
        Some("npm") => Source::Npm,
        _ => LOCK_FILES
            .iter()
            .find(|(file, _)| has_file(file))
            .map_or(Source::Npm, |(_, manager)| *manager),
    }
}

/// A task for each script, by name.
pub(super) fn tasks(package_json: &str, manager: Source) -> Vec<Task> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(package_json) else {
        return Vec::new();
    };
    let Some(scripts) = json.get("scripts").and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    // Sorted, whatever order the file has them in.
    let mut names: Vec<&str> = scripts
        .iter()
        .filter(|(_, command)| command.is_string())
        .map(|(name, _)| name.as_str())
        .collect();
    names.sort_unstable();
    names
        .into_iter()
        .map(|name| {
            task(
                manager,
                name,
                manager.label(),
                &["run", name],
                MatcherKind::Auto,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::super::super::Group;
    use super::super::Local;
    use super::*;

    const PACKAGE: &str = r#"{
        "name": "app",
        "scripts": {
            "build": "tsc -p .",
            "test": "vitest run",
            "test:e2e": "playwright test",
            "lint": "eslint src",
            "dev": "vite",
            "broken": 3
        }
    }"#;

    #[test]
    fn each_script_is_a_task_run_by_the_manager() {
        let tasks = tasks(PACKAGE, Source::Pnpm);

        let labels: Vec<_> = tasks.iter().map(Task::label).collect();
        assert_eq!(
            labels,
            [
                "pnpm: build",
                "pnpm: dev",
                "pnpm: lint",
                "pnpm: test",
                "pnpm: test:e2e"
            ]
        );
        assert_eq!(tasks[0].command, "pnpm");
        assert_eq!(tasks[0].args, ["run", "build"]);
        assert_eq!(tasks[0].matcher, MatcherKind::Auto);
    }

    #[test]
    fn build_and_test_scripts_are_grouped_and_the_plain_ones_are_defaults() {
        let tasks = tasks(PACKAGE, Source::Npm);

        let group = |name: &str| {
            tasks
                .iter()
                .find(|task| task.name == name)
                .map(|task| (task.group, task.default))
        };
        assert_eq!(group("build"), Some((Some(Group::Build), true)));
        assert_eq!(group("test"), Some((Some(Group::Test), true)));
        assert_eq!(group("test:e2e"), Some((Some(Group::Test), false)));
        assert_eq!(group("lint"), Some((None, false)));
    }

    #[test]
    fn a_package_without_scripts_or_json_has_no_tasks() {
        assert_eq!(tasks(r#"{ "name": "a" }"#, Source::Npm), []);
        assert_eq!(tasks(r#"{ "scripts": [] }"#, Source::Npm), []);
        assert_eq!(tasks("not json", Source::Npm), []);
    }

    #[test]
    fn the_manager_is_named_by_the_package_or_its_lock_file() {
        let files = |names: &'static [&'static str]| {
            let names: HashSet<&str> = names.iter().copied().collect();
            move |name: &str| names.contains(name)
        };

        assert_eq!(
            manager(r#"{ "packageManager": "pnpm@9.1.0" }"#, files(&[])),
            Source::Pnpm
        );
        assert_eq!(
            manager(
                r#"{ "packageManager": "yarn@4.0.0+sha1.abc" }"#,
                files(&["package-lock.json"])
            ),
            Source::Yarn
        );
        assert_eq!(manager("{}", files(&["yarn.lock"])), Source::Yarn);
        assert_eq!(manager("{}", files(&["pnpm-lock.yaml"])), Source::Pnpm);
        assert_eq!(manager("{}", files(&["package-lock.json"])), Source::Npm);
        assert_eq!(manager("{}", files(&[])), Source::Npm);
        assert_eq!(manager("not json", files(&[])), Source::Npm);
    }

    #[test]
    fn detection_reads_the_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("package.json"), PACKAGE).expect("write");
        std::fs::write(dir.path().join("yarn.lock"), "").expect("write");

        let tasks = detect(&Local(dir.path()));

        assert_eq!(tasks.len(), 5);
        assert!(tasks.iter().all(|task| task.source == Source::Yarn));
        assert_eq!(detect(&Local(&dir.path().join("missing"))), []);
    }
}
