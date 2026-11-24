//! Replacing the files of a portable Vireo with those of a newer one.
//!
//! The new files are unpacked beside the old ones first. The swap itself is
//! a plan of renames: each file that is there is moved out of the way to a
//! backup, and the new one is moved in. If any step fails the steps taken
//! are undone, so a copy is never left half old and half new. A small helper
//! runs the plan once Vireo has quit, and starts Vireo again afterwards.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::error::{Context as _, Error, Result};

/// The argument that makes the program run the plan in the file after it,
/// instead of opening a window.
pub const HELPER_FLAG: &str = "--apply-update";

/// The suffix of a file moved out of the way.
const BACKUP_SUFFIX: &str = ".vireo-old";

/// The folder inside the copy where an update is unpacked.
const STAGING_DIR: &str = ".vireo-update";

/// How long the helper waits for Vireo to let go of its program.
const QUIT_TIMEOUT: Duration = Duration::from_secs(60);

/// What the helper does, written to a file for it to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapPlan {
    /// The folder of the copy that is updated.
    pub install_dir: PathBuf,
    /// Where the new files are, in the layout of the copy.
    pub staged_dir: PathBuf,
    /// The program to start when it is done.
    pub relaunch: PathBuf,
    /// Where to write what went wrong, if anything did.
    pub log: Option<PathBuf>,
}

/// One move of the swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Moves a file of the old copy out of the way.
    Backup {
        /// The file.
        from: PathBuf,
        /// Where it waits.
        to: PathBuf,
    },
    /// Moves a new file into place.
    Place {
        /// The unpacked file.
        from: PathBuf,
        /// Its place in the copy.
        to: PathBuf,
    },
}

impl SwapPlan {
    /// Unpacks the zip at `zip` beside the copy in `install_dir`, whose
    /// program is `exe`, and plans the swap.
    pub fn prepare(
        zip: &Path,
        install_dir: &Path,
        exe: &Path,
        log: Option<PathBuf>,
    ) -> Result<Self> {
        let staged_dir = install_dir.join(STAGING_DIR);
        if staged_dir.exists() {
            fs::remove_dir_all(&staged_dir)
                .context(|| format!("could not clear {}", staged_dir.display()))?;
        }
        unpack(zip, &staged_dir)?;
        let name = exe
            .file_name()
            .ok_or_else(|| Error::Unsupported("the program has no name".into()))?;
        if !staged_dir.join(name).is_file() {
            return Err(Error::Archive(format!(
                "it has no {}",
                Path::new(name).display()
            )));
        }
        Ok(Self {
            install_dir: install_dir.to_path_buf(),
            staged_dir,
            relaunch: install_dir.join(name),
            log,
        })
    }

    /// The moves that make the copy the new one: for each new file, the old
    /// file of its place if there is one is backed up, and the new one placed.
    pub fn steps(&self) -> Result<Vec<Step>> {
        let mut steps = Vec::new();
        for file in files_below(&self.staged_dir)? {
            let relative = file.strip_prefix(&self.staged_dir).unwrap_or(&file);
            let target = self.install_dir.join(relative);
            if target.is_file() {
                steps.push(Step::Backup {
                    to: backup_of(&target),
                    from: target.clone(),
                });
            }
            steps.push(Step::Place {
                from: file,
                to: target,
            });
        }
        Ok(steps)
    }

    /// Makes the swap, or leaves the copy as it was if any move fails; then
    /// removes the backups and the unpacked files.
    pub fn run(&self) -> Result<()> {
        let steps = self.steps()?;
        let mut done: Vec<&Step> = Vec::new();
        for step in &steps {
            if let Err(err) = step.apply() {
                for step in done.iter().rev() {
                    step.undo();
                }
                return Err(err);
            }
            done.push(step);
        }
        for step in &steps {
            if let Step::Backup { to, .. } = step {
                // Left behind, a backup is cleared at the next start.
                let _ = fs::remove_file(to);
            }
        }
        let _ = fs::remove_dir_all(&self.staged_dir);
        Ok(())
    }
}

impl Step {
    fn apply(&self) -> Result<()> {
        match self {
            Self::Backup { from, to } => {
                if to.exists() {
                    fs::remove_file(to).context(|| format!("could not clear {}", to.display()))?;
                }
                fs::rename(from, to).context(|| format!("could not move {} aside", from.display()))
            }
            Self::Place { from, to } => {
                if let Some(dir) = to.parent() {
                    fs::create_dir_all(dir)
                        .context(|| format!("could not create {}", dir.display()))?;
                }
                fs::rename(from, to).context(|| format!("could not replace {}", to.display()))
            }
        }
    }

    /// Puts back what this step moved, as far as that is possible.
    fn undo(&self) {
        let (Self::Backup { from, to } | Self::Place { from, to }) = self;
        let moved = fs::rename(to, from);
        if let Err(err) = moved {
            warn!("could not undo {self:?}: {err}");
        }
    }
}

fn backup_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(BACKUP_SUFFIX);
    PathBuf::from(name)
}

/// The files below `dir`, in a stable order.
fn files_below(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let entries =
            fs::read_dir(&folder).context(|| format!("could not read {}", folder.display()))?;
        for entry in entries {
            let path = entry
                .context(|| format!("could not read {}", folder.display()))?
                .path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Unpacks the zip into `dest`, refusing entries that would land outside it.
fn unpack(zip: &Path, dest: &Path) -> Result<()> {
    let file = File::open(zip).context(|| format!("could not read {}", zip.display()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|err| Error::Archive(err.to_string()))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| Error::Archive(err.to_string()))?;
        let Some(relative) = entry.enclosed_name() else {
            return Err(Error::Archive(format!(
                "{:?} would be written outside the folder",
                entry.name()
            )));
        };
        let target = dest.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&target)
                .context(|| format!("could not create {}", target.display()))?;
            continue;
        }
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).context(|| format!("could not create {}", dir.display()))?;
        }
        let mut out =
            File::create(&target).context(|| format!("could not write {}", target.display()))?;
        io::copy(&mut entry, &mut out)
            .context(|| format!("could not unpack {}", target.display()))?;
    }
    Ok(())
}

/// Removes what an update that was cut short left in `install_dir`: backups
/// and unpacked files. Call it as Vireo starts.
pub fn clear_leftovers(install_dir: &Path) {
    let _ = fs::remove_dir_all(install_dir.join(STAGING_DIR));
    let Ok(entries) = fs::read_dir(install_dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.to_string_lossy().ends_with(BACKUP_SUFFIX) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Starts the helper from a copy of the running program, so that the
/// program of the copy itself is free to be replaced, and has it run the
/// plan once this process has quit.
pub fn spawn_helper(plan: &SwapPlan, current_exe: &Path) -> Result<()> {
    let dir = helper_dir();
    fs::create_dir_all(&dir).context(|| format!("could not create {}", dir.display()))?;
    clear_helpers(&dir);
    let id = std::process::id();
    let helper = dir.join(format!("vireo-update-{id}.exe"));
    fs::copy(current_exe, &helper)
        .context(|| format!("could not copy {} for the update", current_exe.display()))?;
    let plan_file = dir.join(format!("plan-{id}.json"));
    let text = serde_json::to_string_pretty(plan).map_err(|err| Error::Archive(err.to_string()))?;
    fs::write(&plan_file, text).context(|| format!("could not write {}", plan_file.display()))?;
    let mut command = Command::new(&helper);
    command
        .arg(HELPER_FLAG)
        .arg(&plan_file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    detach(&mut command);
    command
        .spawn()
        .context(|| format!("could not start {}", helper.display()))?;
    Ok(())
}

fn helper_dir() -> PathBuf {
    std::env::temp_dir().join("vireo-update-helper")
}

fn clear_helpers(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let _ = fs::remove_file(path);
    }
}

/// Lets the child outlive this process, with no console of its own.
#[cfg(windows)]
pub(crate) fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt as _;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn detach(_: &mut Command) {}

/// Runs the plan of the file in `args` when they ask for it, which is what
/// the program does instead of opening a window; the exit code to end with.
pub fn run_helper(args: &[OsString]) -> Option<i32> {
    let [flag, plan_file, ..] = args else {
        return None;
    };
    if flag != HELPER_FLAG {
        return None;
    }
    let plan: Result<SwapPlan> = fs::read_to_string(plan_file)
        .context(|| format!("could not read {}", Path::new(plan_file).display()))
        .and_then(|text| {
            serde_json::from_str(&text).map_err(|err| Error::Archive(err.to_string()))
        });
    let plan = match plan {
        Ok(plan) => plan,
        Err(err) => {
            warn!("{err}");
            return Some(1);
        }
    };
    wait_until_free(&plan.relaunch);
    let outcome = plan.run();
    if let Err(err) = &outcome {
        warn!("the update failed: {err}");
        if let Some(log) = &plan.log {
            let _ = fs::write(log, format!("The update could not be applied: {err}\n"));
        }
    }
    // Whether it worked or not, the user gets their editor back.
    let mut command = Command::new(&plan.relaunch);
    detach(&mut command);
    if let Err(err) = command.spawn() {
        warn!("could not start {}: {err}", plan.relaunch.display());
    }
    Some(i32::from(outcome.is_err()))
}

/// Waits until nothing runs from `program`: a program that runs cannot be
/// opened for writing.
fn wait_until_free(program: &Path) {
    let begun = Instant::now();
    while begun.elapsed() < QUIT_TIMEOUT {
        if fs::OpenOptions::new().write(true).open(program).is_ok() {
            return;
        }
        debug!("waiting for {} to quit", program.display());
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn make_zip(path: &Path, files: &[(&str, &str)]) {
        let mut writer = zip::ZipWriter::new(File::create(path).expect("a zip"));
        let options = zip::write::SimpleFileOptions::default();
        for (name, text) in files {
            writer.start_file(*name, options).expect("an entry");
            writer.write_all(text.as_bytes()).expect("a body");
        }
        writer.finish().expect("a finished zip");
    }

    fn copy(dir: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().expect("a parent")).expect("a folder");
            fs::write(path, text).expect("a file");
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).expect("a file")
    }

    struct Setup {
        _root: tempfile::TempDir,
        install: PathBuf,
        zip: PathBuf,
    }

    fn setup(old: &[(&str, &str)], new: &[(&str, &str)]) -> Setup {
        let root = tempfile::tempdir().expect("a folder");
        let install = root.path().join("Vireo");
        fs::create_dir_all(&install).expect("a folder");
        copy(&install, old);
        let zip = root.path().join("new.zip");
        make_zip(&zip, new);
        Setup {
            _root: root,
            install,
            zip,
        }
    }

    fn prepare(setup: &Setup) -> Result<SwapPlan> {
        SwapPlan::prepare(
            &setup.zip,
            &setup.install,
            &setup.install.join("vireo.exe"),
            None,
        )
    }

    #[test]
    fn the_plan_backs_up_old_files_and_places_all_new_ones() {
        let setup = setup(
            &[("vireo.exe", "old"), ("keep.txt", "mine")],
            &[("vireo.exe", "new"), ("docs/NOTICE.txt", "n")],
        );
        let plan = prepare(&setup).expect("a plan");
        let staged = &plan.staged_dir;
        assert_eq!(
            plan.steps().expect("steps"),
            [
                Step::Place {
                    from: staged.join("docs").join("NOTICE.txt"),
                    to: setup.install.join("docs").join("NOTICE.txt"),
                },
                Step::Backup {
                    from: setup.install.join("vireo.exe"),
                    to: setup.install.join("vireo.exe.vireo-old"),
                },
                Step::Place {
                    from: staged.join("vireo.exe"),
                    to: setup.install.join("vireo.exe"),
                },
            ]
        );
    }

    #[test]
    fn running_the_plan_swaps_the_files_and_cleans_up() {
        let setup = setup(
            &[("vireo.exe", "old"), ("keep.txt", "mine")],
            &[("vireo.exe", "new"), ("docs/NOTICE.txt", "n")],
        );
        let plan = prepare(&setup).expect("a plan");
        plan.run().expect("a swap");
        assert_eq!(read(&setup.install.join("vireo.exe")), "new");
        assert_eq!(read(&setup.install.join("docs").join("NOTICE.txt")), "n");
        assert_eq!(
            read(&setup.install.join("keep.txt")),
            "mine",
            "not in the zip"
        );
        assert!(!setup.install.join("vireo.exe.vireo-old").exists());
        assert!(!plan.staged_dir.exists());
    }

    #[test]
    fn a_failed_swap_leaves_the_old_copy_as_it_was() {
        let setup = setup(
            &[("a.txt", "old a"), ("vireo.exe", "old")],
            &[("a.txt", "new a"), ("vireo.exe", "new"), ("z.txt", "new z")],
        );
        let plan = prepare(&setup).expect("a plan");
        // A folder where a new file belongs makes the last move fail.
        fs::create_dir_all(setup.install.join("z.txt").join("inner")).expect("a folder");
        assert!(plan.run().is_err());
        assert_eq!(read(&setup.install.join("a.txt")), "old a");
        assert_eq!(read(&setup.install.join("vireo.exe")), "old");
        assert!(!setup.install.join("a.txt.vireo-old").exists());
        assert!(!setup.install.join("vireo.exe.vireo-old").exists());
    }

    #[test]
    fn a_zip_without_the_program_is_refused() {
        let setup = setup(&[("vireo.exe", "old")], &[("README.txt", "hi")]);
        assert!(matches!(prepare(&setup), Err(Error::Archive(_))));
    }

    #[test]
    fn a_zip_cannot_write_outside_its_folder() {
        let setup = setup(
            &[("vireo.exe", "old")],
            &[("../evil.txt", "x"), ("vireo.exe", "n")],
        );
        assert!(matches!(prepare(&setup), Err(Error::Archive(_))));
        assert!(
            !setup
                .install
                .parent()
                .expect("a parent")
                .join("evil.txt")
                .exists()
        );
    }

    #[test]
    fn a_plan_survives_the_file_it_travels_in() {
        let plan = SwapPlan {
            install_dir: PathBuf::from("C:/Apps/Vireo"),
            staged_dir: PathBuf::from("C:/Apps/Vireo/.vireo-update"),
            relaunch: PathBuf::from("C:/Apps/Vireo/vireo.exe"),
            log: Some(PathBuf::from("C:/Users/me/update.log")),
        };
        let text = serde_json::to_string(&plan).expect("text");
        assert_eq!(
            serde_json::from_str::<SwapPlan>(&text).expect("a plan"),
            plan
        );
    }

    #[test]
    fn leftovers_are_cleared() {
        let setup = setup(
            &[("vireo.exe", "x"), ("vireo.exe.vireo-old", "o")],
            &[("vireo.exe", "n")],
        );
        fs::create_dir_all(setup.install.join(STAGING_DIR)).expect("a folder");
        clear_leftovers(&setup.install);
        assert!(setup.install.join("vireo.exe").exists());
        assert!(!setup.install.join("vireo.exe.vireo-old").exists());
        assert!(!setup.install.join(STAGING_DIR).exists());
    }

    #[test]
    fn the_helper_ignores_other_arguments() {
        assert_eq!(run_helper(&[]), None);
        assert_eq!(run_helper(&[OsString::from("--new-instance")]), None);
        assert_eq!(
            run_helper(&[OsString::from(HELPER_FLAG), OsString::from("missing.json")]),
            Some(1)
        );
    }
}
