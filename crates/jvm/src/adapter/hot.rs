//! Code changes that go into a running program: when the classes of the project are built again
//! while it is stopped, the machine is given the new code of the classes it has loaded, as
//! the program goes on, which it can do for changes that keep the shape of a class.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Adapter;

/// The folders of classes of the program, and when they were last looked at.
#[derive(Debug)]
pub struct Hot {
    folders: Vec<PathBuf>,
    checked: SystemTime,
}

impl Hot {
    /// Watches the folders among `class_path`, which are the ones builds write classes to.
    pub fn new(class_path: &[String]) -> Self {
        Self {
            folders: class_path
                .iter()
                .map(PathBuf::from)
                .filter(|path| path.is_dir())
                .collect(),
            checked: SystemTime::now(),
        }
    }

    /// The classes written since the last time, as their names and files.
    pub fn changed(&mut self) -> Vec<(String, PathBuf)> {
        let before = SystemTime::now();
        let mut found = Vec::new();
        for folder in &self.folders {
            walk(folder, folder, self.checked, &mut found);
        }
        self.checked = before;
        found
    }
}

fn walk(base: &Path, dir: &Path, since: SystemTime, found: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk(base, &path, since, found);
        } else if path.extension().is_some_and(|ext| ext == "class")
            && entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| modified > since)
            && let Some(name) = class_name(base, &path)
        {
            found.push((name, path));
        }
    }
}

/// The class a file of `base` holds: `app/Main$Part.class` is `app.Main$Part`.
fn class_name(base: &Path, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(base).ok()?.with_extension("");
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let name = parts.join(".");
    (!name.ends_with("module-info") && !name.ends_with("package-info")).then_some(name)
}

impl Adapter {
    /// Gives the machine the classes that were built since the last time, those of them that it
    /// has loaded; says what came of it in the console.
    pub(super) fn apply_changes(&mut self) {
        let Some(hot) = self.hot.as_mut() else {
            return;
        };
        let changed = hot.changed();
        let Some(vm) = self.vm.as_mut() else {
            return;
        };
        let mut classes = Vec::new();
        let mut names = Vec::new();
        for (name, file) in changed {
            let (Ok(Some(id)), Ok(bytes)) = (vm.find_class(&name), std::fs::read(&file)) else {
                continue;
            };
            classes.push((id, bytes));
            names.push(name);
        }
        if classes.is_empty() {
            return;
        }
        match vm.conn.redefine_classes(&classes) {
            Ok(()) => {
                vm.forget(&classes.iter().map(|(id, _)| *id).collect::<Vec<_>>());
                self.out.output(
                    "console",
                    &format!("Applied the code changes of {}.\n", names.join(", ")),
                );
                for at in 0..self.breakpoints.files.len() {
                    self.drop_requests(at);
                    self.place_file(at);
                }
            }
            Err(error) => self.out.output(
                "console",
                &format!(
                    "The code changes of {} could not be applied ({error}). Changes that add or remove fields or methods need the program to be started again.\n",
                    names.join(", ")
                ),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_written_since_the_last_look_are_named_by_their_folders() {
        let folder = tempfile::tempdir().expect("folder");
        let out = folder.path().join("out");
        std::fs::create_dir_all(out.join("app")).expect("folders");
        let mut hot = Hot::new(&[out.display().to_string(), "lib/a.jar".to_owned()]);
        assert_eq!(hot.changed(), Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(out.join("app/Main$Part.class"), "x").expect("a class");
        std::fs::write(out.join("app/notes.txt"), "x").expect("a file");
        std::fs::write(out.join("module-info.class"), "x").expect("a module");
        let names: Vec<String> = hot.changed().into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["app.Main$Part"]);
        // It was looked at, so it is not new again.
        assert_eq!(hot.changed(), Vec::new());
    }
}
