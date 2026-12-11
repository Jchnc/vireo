//! The files tools write their results to: where they are, so that the
//! command and the parser agree, and reading them once a run ends.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::model::Event;
use super::runner::OutputParser;

/// The most a report may hold, far above what a run of tests writes.
const LONGEST_REPORT: u64 = 256 * 1024 * 1024;

/// The folder the reports are kept in, outside the projects so they stay clean. It is the user's
/// own, in the cache of the configuration folder, where no one else can put a link or a file
/// for a tool to write through. Without a configuration folder it is a new folder with a name
/// of its own in the temporary folder, made for this run of the program.
fn reports() -> PathBuf {
    static OTHERWISE: OnceLock<PathBuf> = OnceLock::new();
    if let Some(config) = vireo_platform::config_dir() {
        return config.join("cache").join("test-reports");
    }
    OTHERWISE
        .get_or_init(|| {
            tempfile::Builder::new()
                .prefix("vireo-tests-")
                .tempdir()
                .map_or_else(
                    |_| std::env::temp_dir().join(format!("vireo-tests-{}", std::process::id())),
                    tempfile::TempDir::keep,
                )
        })
        .clone()
}

/// The file called `name` that the tool `runner` writes for the project in
/// `dir`. It belongs to the project, so that windows on other projects do
/// not read each other's results.
pub(crate) fn path(dir: &Path, runner: &str, name: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    dir.hash(&mut hasher);
    reports()
        .join(format!("{:016x}", hasher.finish()))
        .join(format!("{runner}-{name}"))
}

/// As [`path`], once the file of an earlier run is gone, so that results
/// that are not the next run's are never read.
pub(crate) fn fresh(dir: &Path, runner: &str, name: &str) -> PathBuf {
    let file = path(dir, runner, name);
    let _ = std::fs::remove_file(&file);
    if let Some(parent) = file.parent() {
        private_folder(parent);
    }
    file
}

/// Makes the folder `dir` and those above it, for the user alone where the system has modes.
fn private_folder(dir: &Path) {
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        folder.mode(0o700);
    }
    let _ = folder.create(dir);
}

/// The text of the file, without a byte order mark, when it is there and is a file of a size a
/// report can have.
pub(crate) fn read(file: &Path) -> Option<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(LONGEST_REPORT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > LONGEST_REPORT {
        return None;
    }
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

    #[cfg(unix)]
    #[test]
    fn the_folder_of_a_report_is_the_users_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let file = fresh(Path::new("/vireo-private-test"), "x", "report.json");
        let folder = file.parent().expect("a folder");
        let mode = std::fs::metadata(folder)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }

    #[test]
    fn a_report_that_is_not_a_file_is_not_read() {
        let dir = tempfile::tempdir().expect("a folder");
        assert_eq!(read(dir.path()), None);
    }
}
