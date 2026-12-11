//! The problems tasks reported, kept by task: a task's new run replaces
//! what its last one found and leaves the others alone.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use super::matcher::Finding;

/// A problem with the file it names resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reported {
    pub path: PathBuf,
    pub finding: Finding,
}

#[derive(Default)]
pub(crate) struct Store {
    by_task: BTreeMap<String, Vec<Reported>>,
}

impl Store {
    /// Forgets what `task` reported; whether there was anything.
    pub fn clear(&mut self, task: &str) -> bool {
        self.by_task
            .remove(task)
            .is_some_and(|found| !found.is_empty())
    }

    /// Takes the problems `task` found, printed relative to `cwd` when not
    /// absolute; so are the places they point at and the files their fixes
    /// change. A problem already kept for the task, the same message at the
    /// same place, is kept once. Whether anything was added.
    pub fn add(
        &mut self,
        task: &str,
        cwd: &Path,
        findings: impl IntoIterator<Item = Finding>,
    ) -> bool {
        let mut added = false;
        for mut finding in findings {
            let path = resolve(cwd, &finding.path);
            // The other places a problem names are resolved as its own is.
            let full = |printed: &str| resolve(cwd, printed).to_string_lossy().into_owned();
            for related in &mut finding.related {
                related.path = full(&related.path);
            }
            for edit in finding.fixes.iter_mut().flat_map(|fix| &mut fix.edits) {
                edit.path = full(&edit.path);
            }
            let kept = self.by_task.entry(task.to_owned()).or_default();
            let known = kept.iter().any(|known| {
                known.path == path
                    && known.finding.line == finding.line
                    && known.finding.column == finding.column
                    && known.finding.severity == finding.severity
                    && known.finding.message == finding.message
            });
            if !known {
                kept.push(Reported { path, finding });
                added = true;
            }
        }
        added
    }

    /// Every problem, with the task that reported it.
    pub fn all(&self) -> impl Iterator<Item = (&str, &Reported)> {
        self.by_task
            .iter()
            .flat_map(|(task, found)| found.iter().map(move |reported| (task.as_str(), reported)))
    }

    /// The problems in `path`, with the task that reported each.
    pub fn in_file<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = (&'a str, &'a Reported)> {
        self.all()
            .filter(move |(_, reported)| reported.path == path)
    }
}

/// The file a problem names: `printed` as is when absolute, otherwise
/// under `cwd`, with `.` and `..` folded away. A tool that ran on a host
/// prints the host's paths, which are mapped to where this machine knows them.
fn resolve(cwd: &Path, printed: &str) -> PathBuf {
    if let Some(root) = vireo_remote::alias_of(cwd).map(vireo_remote::root_for) {
        return on_host(&root, cwd, printed);
    }
    let path = Path::new(printed);
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let mut out = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The place in the folder of the host `root` that `printed` names, a path of the host which is
/// absolute or from `cwd`. Whatever the tool printed stays on the host: `..` stops at the host's
/// `/`, as there, and a drive or a backslash is a part of a name, not a way to a file of this
/// machine.
fn on_host(root: &Path, cwd: &Path, printed: &str) -> PathBuf {
    let printed = printed.replace('\\', "/");
    let mut parts: Vec<String> = if printed.starts_with('/') {
        Vec::new()
    } else {
        cwd.strip_prefix(root)
            .map(|inside| {
                inside
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    for part in printed.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name.to_owned()),
        }
    }
    let mut out = root.to_path_buf();
    for part in parts {
        // A `:` in a part would make Windows read it as a drive and leave the host's folder.
        out.push(if cfg!(windows) {
            part.replace(':', "_")
        } else {
            part
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::matcher::Severity;
    use super::*;

    fn finding(path: &str, line: u32, message: &str) -> Finding {
        Finding {
            path: path.to_owned(),
            line,
            column: 1,
            end_column: None,
            severity: Severity::Error,
            message: message.to_owned(),
            code: None,
            source: "cargo",
            code_url: None,
            related: Vec::new(),
            notes: Vec::new(),
            fixes: Vec::new(),
        }
    }

    fn root() -> PathBuf {
        std::env::temp_dir().join("vireo-store-test")
    }

    #[test]
    fn the_paths_a_tool_printed_on_a_host_are_mapped_to_where_this_machine_knows_them() {
        let host = vireo_remote::root_for("box");
        let cwd = host.join("home").join("me").join("proj");
        let mut store = Store::default();

        store.add(
            "make:build",
            &cwd,
            [
                // Absolute on the host, with the separators a Windows join leaves.
                finding("/home/me/proj/src\\a.rs", 1, "absolute"),
                finding("src/b.rs", 1, "relative"),
                finding("../shared/c.rs", 1, "above"),
                finding("/home/me/.cargo/registry/d.rs", 1, "elsewhere"),
            ],
        );

        let paths: Vec<PathBuf> = store
            .all()
            .map(|(_, reported)| reported.path.clone())
            .collect();
        assert_eq!(
            paths,
            [
                cwd.join("src").join("a.rs"),
                cwd.join("src").join("b.rs"),
                host.join("home").join("me").join("shared").join("c.rs"),
                host.join("home")
                    .join("me")
                    .join(".cargo")
                    .join("registry")
                    .join("d.rs"),
            ]
        );
    }

    #[test]
    fn a_path_a_host_printed_does_not_leave_the_folder_of_the_host() {
        let host = vireo_remote::root_for("box");
        let cwd = host.join("home").join("me").join("proj");
        let mut store = Store::default();

        store.add(
            "make:build",
            &cwd,
            [
                finding("/../../etc/passwd", 1, "above the root"),
                finding("../../../../../../../x.rs", 1, "climbing"),
                finding("C:/Users/me/x.rs", 1, "a drive"),
                finding("\\\\share\\folder\\x.rs", 1, "a share"),
            ],
        );

        let paths: Vec<PathBuf> = store
            .all()
            .map(|(_, reported)| reported.path.clone())
            .collect();
        assert_eq!(paths.len(), 4);
        for path in &paths {
            assert!(path.starts_with(&host), "{}", path.display());
        }
        assert_eq!(paths[0], host.join("etc").join("passwd"));
        assert_eq!(paths[1], host.join("x.rs"));
        assert_eq!(paths[3], host.join("share").join("folder").join("x.rs"));
    }

    #[test]
    fn the_places_a_problem_names_are_resolved_like_its_own() {
        use super::super::matcher::{Fix, FixEdit, Related};
        let root = root();
        let mut problem = finding("src/main.rs", 3, "moved");
        problem.related.push(Related {
            path: "src/lib.rs".to_owned(),
            line: 1,
            column: 1,
            message: "first use".to_owned(),
        });
        problem.fixes.push(Fix {
            title: "Clone it".to_owned(),
            certain: true,
            edits: vec![FixEdit {
                path: "./src/main.rs".to_owned(),
                line: 3,
                column: 1,
                end_line: 3,
                end_column: 1,
                original: None,
                text: ".clone()".to_owned(),
            }],
        });
        let mut store = Store::default();

        store.add("cargo:check", &root, [problem]);

        let (_, reported) = store.all().next().expect("a problem");
        let main = root.join("src").join("main.rs");
        assert_eq!(
            Path::new(&reported.finding.related[0].path),
            root.join("src").join("lib.rs")
        );
        assert_eq!(Path::new(&reported.finding.fixes[0].edits[0].path), main);
        assert_eq!(reported.path, main);
    }

    #[test]
    fn relative_paths_are_resolved_against_where_the_task_ran() {
        let root = root();
        let mut store = Store::default();

        store.add(
            "cargo:build",
            &root,
            [
                finding("src/main.rs", 1, "a"),
                finding("./crates/../src/lib.rs", 2, "b"),
            ],
        );

        let paths: Vec<_> = store
            .all()
            .map(|(_, reported)| reported.path.clone())
            .collect();
        assert_eq!(
            paths,
            [
                root.join("src").join("main.rs"),
                root.join("src").join("lib.rs")
            ]
        );
    }

    #[test]
    fn absolute_paths_are_kept() {
        let absolute = root().join("elsewhere").join("a.rs");
        let mut store = Store::default();

        store.add(
            "t",
            Path::new("ignored"),
            [finding(&absolute.to_string_lossy(), 1, "a")],
        );

        assert_eq!(store.in_file(&absolute).count(), 1);
    }

    #[test]
    fn the_same_problem_is_kept_once() {
        let root = root();
        let mut store = Store::default();

        assert!(store.add("t", &root, [finding("a.rs", 1, "x")]));
        assert!(!store.add("t", &root, [finding("a.rs", 1, "x")]));
        assert!(store.add(
            "t",
            &root,
            [finding("a.rs", 1, "y"), finding("a.rs", 2, "x")]
        ));

        assert_eq!(store.all().count(), 3);
    }

    #[test]
    fn clearing_a_task_leaves_the_others() {
        let root = root();
        let mut store = Store::default();
        store.add("cargo:build", &root, [finding("a.rs", 1, "x")]);
        store.add("npm:lint", &root, [finding("b.js", 1, "y")]);

        assert!(store.clear("cargo:build"));
        assert!(!store.clear("cargo:build"));

        let tasks: Vec<_> = store.all().map(|(task, _)| task).collect();
        assert_eq!(tasks, ["npm:lint"]);
        store.clear("npm:lint");
        assert_eq!(store.all().count(), 0);
    }

    #[test]
    fn a_file_lists_the_problems_of_every_task() {
        let root = root();
        let mut store = Store::default();
        store.add("a", &root, [finding("x.rs", 1, "one")]);
        store.add(
            "b",
            &root,
            [finding("x.rs", 2, "two"), finding("y.rs", 3, "three")],
        );

        let path = root.join("x.rs");
        let messages: Vec<_> = store
            .in_file(&path)
            .map(|(_, reported)| reported.finding.message.as_str())
            .collect();

        assert_eq!(messages, ["one", "two"]);
    }
}
