//! The files tools write their results to: where they are, so that the
//! command and the parser agree, and reading them once a run ends.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};

use super::model::Event;
use super::runner::OutputParser;

/// The file called `name` that the tool `runner` writes for the project in
/// `dir`. It is in the temporary folder, so projects stay clean, and
/// belongs to the project, so that windows on other projects do not read
/// each other's results.
pub(crate) fn path(dir: &Path, runner: &str, name: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    dir.hash(&mut hasher);
    std::env::temp_dir()
        .join("vireo-tests")
        .join(format!("{:016x}", hasher.finish()))
        .join(format!("{runner}-{name}"))
}

/// As [`path`], once the file of an earlier run is gone, so that results
/// that are not the next run's are never read.
pub(crate) fn fresh(dir: &Path, runner: &str, name: &str) -> PathBuf {
    let file = path(dir, runner, name);
    let _ = std::fs::remove_file(&file);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    file
}

/// The text of the file, without a byte order mark, when it is there.
pub(crate) fn read(file: &Path) -> Option<String> {
    let bytes = std::fs::read(file).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(text.trim_start_matches('\u{feff}').to_owned())
}

/// Reads a run by what the tool printed while it ran and, once it ended,
/// by the report it wrote to a file.
pub(crate) struct FileReport {
    file: PathBuf,
    dir: PathBuf,
    /// What one line printed says, for the tools whose output lists the
    /// tests as they finish.
    live: fn(&str, &Path) -> Vec<Event>,
    /// What the report's text says, in the folder of the project.
    read: fn(&str, &Path) -> Vec<Event>,
}

impl FileReport {
    /// A parser that reads `file`, the report of a run in `dir`, with `read`
    /// when the run ends, and the lines with `live`.
    pub fn reading(
        dir: &Path,
        file: PathBuf,
        live: fn(&str, &Path) -> Vec<Event>,
        read: fn(&str, &Path) -> Vec<Event>,
    ) -> Box<dyn OutputParser> {
        Box::new(Self {
            file,
            dir: dir.to_path_buf(),
            live,
            read,
        })
    }

    /// A parser for a tool whose output says nothing of its tests while
    /// it runs.
    pub fn at_the_end(
        dir: &Path,
        file: PathBuf,
        read: fn(&str, &Path) -> Vec<Event>,
    ) -> Box<dyn OutputParser> {
        Self::reading(dir, file, |_, _| Vec::new(), read)
    }
}

impl OutputParser for FileReport {
    fn feed(&mut self, line: &str) -> Vec<Event> {
        (self.live)(line, &self.dir)
    }

    fn finish(&mut self) -> Vec<Event> {
        read(&self.file).map_or_else(Vec::new, |text| (self.read)(&text, &self.dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_belongs_to_its_project_and_tool() {
        let a = path(Path::new("/p/a"), "vitest", "report.json");
        let b = path(Path::new("/p/b"), "vitest", "report.json");
        let jest = path(Path::new("/p/a"), "jest", "report.json");

        assert_ne!(a, b);
        assert_ne!(a, jest);
        assert_eq!(a, path(Path::new("/p/a"), "vitest", "report.json"));
        assert!(a.ends_with("vitest-report.json"));
    }

    #[test]
    fn a_fresh_report_has_no_old_results() {
        let dir = Path::new("/vireo-fresh-test");
        let file = fresh(dir, "x", "report.json");
        std::fs::write(&file, "old").expect("written");

        let again = fresh(dir, "x", "report.json");

        assert_eq!(file, again);
        assert_eq!(read(&again), None);
        assert!(again.parent().is_some_and(Path::is_dir));
    }

    #[test]
    fn a_byte_order_mark_is_not_part_of_the_text() {
        let dir = tempfile::tempdir().expect("a folder");
        let file = dir.path().join("a.xml");
        std::fs::write(&file, "\u{feff}<a/>").expect("written");

        assert_eq!(read(&file).as_deref(), Some("<a/>"));
    }
}
