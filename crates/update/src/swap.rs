//! Replacing the files of a copy of Vireo with those of a newer one: the
//! files of a portable copy on Windows, the program of a copy that
//! `install.sh` put in place on Linux, the bundle of an application on macOS.
//!
//! The new files are unpacked beside the old ones first. The swap itself is
//! a plan of moves: each file or folder that is there is kept aside as a
//! backup, and the new one is moved in. On Unix the backup is another name
//! for the old file, so that the new one replaces it in a single move, and a
//! program that is running goes on from its old file. If any step fails the
//! steps taken are undone, so a copy is never left half old and half new. A
//! small helper runs the plan once Vireo has quit, and starts Vireo again
//! afterwards.
//!
//! The same helper also runs a program to its end instead of moving files: the
//! installer of Windows, or the system's package installer on Linux. Either
//! way, whether the update worked or not, it starts Vireo again, and says
//! what went wrong in a log that the next start tells the person about, so a
//! failed update leaves the old version running and launchable.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::error::{Context as _, Error, Result};
use crate::unpack;

/// The argument that makes the program run the plan in the file after it,
/// instead of opening a window.
pub const HELPER_FLAG: &str = "--apply-update";

/// The suffix of a file moved out of the way.
const BACKUP_SUFFIX: &str = ".vireo-old";

/// The folder of a copy on Windows, beside the program, that holds the console launcher.
const LAUNCHER_DIR: &str = "bin";

/// The folder inside the copy where an update is unpacked.
const STAGING_DIR: &str = ".vireo-update";

/// The folder of the staging folder where a zip is unpacked before its
/// application is picked out of it.
const UNPACKED_DIR: &str = "unpacked";

/// The name of the program in the archive of a Linux release.
const ARCHIVE_PROGRAM: &str = "vireo";

/// What opens an application on macOS, and starts it again once it has quit.
const OPEN: &str = "/usr/bin/open";

/// How long the helper waits for Vireo to let go of its program.
const QUIT_TIMEOUT: Duration = Duration::from_secs(60);

/// A program the helper runs to its end, in place of moving files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// What to run.
    pub path: PathBuf,
    /// Its arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
}

/// What the unpacked files are moved as.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Units {
    /// Each file below the staged folder, at its place in the copy: files
    /// the copy has and the update does not are left alone.
    #[default]
    Files,
    /// Each file or folder directly in the staged folder, whole: a folder
    /// replaces the one of its name altogether.
    Entries,
}

/// What the helper does, written to a file for it to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapPlan {
    /// The folder of the copy that is updated.
    pub install_dir: PathBuf,
    /// Where the new files are, in the layout of the copy.
    pub staged_dir: PathBuf,
    /// How the staged files are moved.
    #[serde(default)]
    pub units: Units,
    /// The program that has to have quit before the swap; the one that is
    /// started again when this is not said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<PathBuf>,
    /// The program to start when it is done.
    pub relaunch: PathBuf,
    /// The arguments it is started with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relaunch_args: Vec<PathBuf>,
    /// Where to write what went wrong, if anything did.
    pub log: Option<PathBuf>,
    /// A program to run to its end instead of moving files, once Vireo has
    /// quit: the installer, which does the work itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Program>,
    /// Whether to start the program again when it is done. A person who
    /// updates from a terminal does not want a window to open.
    #[serde(default = "restart_by_default")]
    pub restart: bool,
}

fn restart_by_default() -> bool {
    true
}

/// One move of the swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Keeps a file or folder of the old copy aside.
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
    /// program is `exe`, and plans the swap of its files.
    pub fn prepare(
        zip: &Path,
        install_dir: &Path,
        exe: &Path,
        log: Option<PathBuf>,
    ) -> Result<Self> {
        let staged_dir = fresh_staging(install_dir)?;
        unpack::unzip(zip, &staged_dir)?;
        let name = file_name_of(exe)?;
        if !staged_dir.join(name).is_file() {
            return Err(Error::Archive(format!(
                "it has no {}",
                Path::new(name).display()
            )));
        }
        Ok(Self {
            install_dir: install_dir.to_path_buf(),
            staged_dir,
            units: Units::Files,
            running: None,
            relaunch: install_dir.join(name),
            relaunch_args: Vec::new(),
            log,
            command: None,
            restart: true,
        })
    }

    /// Takes the program of the Linux archive at `archive` and plans the
    /// swap of the program `exe`, which is the copy `install.sh` put in
    /// place, for it. Nothing else of the copy is touched.
    pub fn prepare_archive(archive: &Path, exe: &Path, log: Option<PathBuf>) -> Result<Self> {
        let install_dir = parent_of(exe)?;
        let name = file_name_of(exe)?;
        let staged_dir = fresh_staging(install_dir)?;
        unpack::untar_program(archive, ARCHIVE_PROGRAM, &staged_dir.join(name))?;
        Ok(Self {
            install_dir: install_dir.to_path_buf(),
            staged_dir,
            units: Units::Files,
            running: None,
            relaunch: exe.to_path_buf(),
            relaunch_args: Vec::new(),
            log,
            command: None,
            restart: true,
        })
    }

    /// A plan that has the helper run `command` to its end, once Vireo has
    /// quit, and start the program `exe` again: an installer updates the
    /// copy by itself.
    pub fn run_command(command: Program, exe: &Path, log: Option<PathBuf>) -> Result<Self> {
        let install_dir = parent_of(exe)?.to_path_buf();
        Ok(Self {
            staged_dir: install_dir.join(STAGING_DIR),
            install_dir,
            units: Units::Files,
            running: None,
            relaunch: exe.to_path_buf(),
            relaunch_args: Vec::new(),
            log,
            command: Some(command),
            restart: true,
        })
    }

    /// Unpacks the zip of a macOS release at `zip`, takes the application
    /// out of it and plans the swap of the bundle `bundle`, which holds the
    /// running program `exe`, for it. The new application takes the name of
    /// the old, and starts again as a new instance.
    pub fn prepare_bundle(
        zip: &Path,
        bundle: &Path,
        exe: &Path,
        log: Option<PathBuf>,
    ) -> Result<Self> {
        let install_dir = parent_of(bundle)?;
        let name = file_name_of(bundle)?;
        let program = exe
            .strip_prefix(bundle)
            .map_err(|_| Error::Unsupported("the program is not inside its application".into()))?;
        let staged_dir = fresh_staging(install_dir)?;
        let unpacked = staged_dir.join(UNPACKED_DIR);
        unpack::unzip(zip, &unpacked)?;
        let app = the_application_in(&unpacked)?;
        let new_program = app.join(program);
        if !new_program.is_file() {
            return Err(Error::Archive(format!("it has no {}", program.display())));
        }
        unpack::make_program(&new_program)?;
        let placed = staged_dir.join(name);
        fs::rename(&app, &placed).context(|| format!("could not prepare {}", placed.display()))?;
        fs::remove_dir_all(&unpacked)
            .context(|| format!("could not clear {}", unpacked.display()))?;
        Ok(Self {
            install_dir: install_dir.to_path_buf(),
            staged_dir,
            units: Units::Entries,
            running: Some(exe.to_path_buf()),
            relaunch: PathBuf::from(OPEN),
            relaunch_args: vec![PathBuf::from("-n"), bundle.to_path_buf()],
            log,
            command: None,
            restart: true,
        })
    }

    /// The moves that make the copy the new one: for each new file, the old
    /// file of its place if there is one is kept aside, and the new one placed.
    pub fn steps(&self) -> Result<Vec<Step>> {
        let mut steps = Vec::new();
        for unit in self.moved()? {
            let relative = unit.strip_prefix(&self.staged_dir).unwrap_or(&unit);
            let target = self.install_dir.join(relative);
            let present = match self.units {
                Units::Files => target.is_file(),
                Units::Entries => fs::symlink_metadata(&target).is_ok(),
            };
            if present {
                steps.push(Step::Backup {
                    to: backup_of(&target),
                    from: target.clone(),
                });
            }
            steps.push(Step::Place {
                from: unit,
                to: target,
            });
        }
        Ok(steps)
    }

    /// What is moved, in a stable order.
    fn moved(&self) -> Result<Vec<PathBuf>> {
        match self.units {
            Units::Files => files_below(&self.staged_dir),
            Units::Entries => entries_of(&self.staged_dir),
        }
    }

    /// Does what the plan says: runs its program to the end, or makes the
    /// swap.
    pub fn execute(&self) -> Result<()> {
        match &self.command {
            Some(command) => run_to_end(command),
            None => self.run(),
        }
    }

    /// Makes the swap, or leaves the copy as it was if any move fails; then
    /// removes the backups and the unpacked files.
    pub fn run(&self) -> Result<()> {
        let steps = self.steps()?;
        apply_all(&steps)?;
        for step in &steps {
            if let Step::Backup { to, .. } = step {
                // Left behind, a backup is cleared at the next start.
                let _ = remove_any(to);
            }
        }
        let _ = fs::remove_dir_all(&self.staged_dir);
        Ok(())
    }
}

/// Runs `program` and waits for it. A program that fails has its own words
/// for it on its error output, which the person gets to read.
fn run_to_end(program: &Program) -> Result<()> {
    let output = Command::new(&program.path)
        .args(&program.args)
        .stdin(Stdio::null())
        .output()
        .context(|| format!("could not start {}", program.path.display()))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let said = said.trim();
    let name = Path::new(program.path.file_name().unwrap_or(program.path.as_os_str()))
        .display()
        .to_string();
    Err(Error::Install(if said.is_empty() {
        format!("{name} ended with {}", output.status)
    } else {
        format!("{name} ended with {}: {}", output.status, tail(said, 400))
    }))
}

/// The last `max` characters of `text`.
fn tail(text: &str, max: usize) -> &str {
    let count = text.chars().count();
    if count <= max {
        return text;
    }
    let start = text
        .char_indices()
        .nth(count - max)
        .map_or(0, |(index, _)| index);
    &text[start..]
}

/// Makes the moves in order, and takes back those made if one fails.
fn apply_all(steps: &[Step]) -> Result<()> {
    let mut done: Vec<&Step> = Vec::new();
    for step in steps {
        if let Err(err) = step.apply() {
            for step in done.iter().rev() {
                step.undo();
            }
            return Err(err);
        }
        done.push(step);
    }
    Ok(())
}

impl Step {
    fn apply(&self) -> Result<()> {
        match self {
            Self::Backup { from, to } => {
                remove_any(to).context(|| format!("could not clear {}", to.display()))?;
                keep_aside(from, to).context(|| format!("could not move {} aside", from.display()))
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
        let moved = match self {
            // A file that is still in its place was only linked: what waits
            // beside it is just removed.
            Self::Backup { from, to } if from.exists() => remove_any(to),
            Self::Backup { from, to } | Self::Place { from, to } => fs::rename(to, from),
        };
        if let Err(err) = moved {
            warn!("could not undo {self:?}: {err}");
        }
    }
}

/// Keeps `from` at `to`. A file on Unix gets a second name there instead of
/// being moved, which leaves it where it is for the new file to replace in a
/// single move; where that cannot be, it is moved.
fn keep_aside(from: &Path, to: &Path) -> io::Result<()> {
    if cfg!(unix) && from.is_file() && fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    fs::rename(from, to)
}

/// Removes a file, a link or a folder with what is in it; nothing at the
/// path is not a failure.
fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn backup_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(BACKUP_SUFFIX);
    PathBuf::from(name)
}

fn parent_of(path: &Path) -> Result<&Path> {
    path.parent()
        .ok_or_else(|| Error::Unsupported(format!("{} has no folder", path.display())))
}

fn file_name_of(path: &Path) -> Result<&std::ffi::OsStr> {
    path.file_name()
        .ok_or_else(|| Error::Unsupported(format!("{} has no name", path.display())))
}

/// The empty staging folder of the copy in `install_dir`, which is not made
/// until something is unpacked into it.
fn fresh_staging(install_dir: &Path) -> Result<PathBuf> {
    let staged_dir = install_dir.join(STAGING_DIR);
    if staged_dir.exists() {
        fs::remove_dir_all(&staged_dir)
            .context(|| format!("could not clear {}", staged_dir.display()))?;
    }
    Ok(staged_dir)
}

/// The one application, a folder named `….app`, that `dir` holds.
fn the_application_in(dir: &Path) -> Result<PathBuf> {
    let mut apps = entries_of(dir)?
        .into_iter()
        .filter(|path| path.is_dir() && path.extension().is_some_and(|ext| ext == "app"));
    match (apps.next(), apps.next()) {
        (Some(app), None) => Ok(app),
        (None, _) => Err(Error::Archive("it has no application".into())),
        (Some(_), Some(_)) => Err(Error::Archive("it has more than one application".into())),
    }
}

/// What is directly in `dir`, in a stable order.
fn entries_of(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).context(|| format!("could not read {}", dir.display()))? {
        entries.push(
            entry
                .context(|| format!("could not read {}", dir.display()))?
                .path(),
        );
    }
    entries.sort();
    Ok(entries)
}

/// The files below `dir`, in a stable order.
fn files_below(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for path in entries_of(&folder)? {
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

/// What the helper wrote of an update that failed, at `log`, if it did; the
/// file is removed, so the person is told once.
pub fn take_failure(log: &Path) -> Option<String> {
    let text = fs::read_to_string(log).ok()?;
    let _ = fs::remove_file(log);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Removes what an update that was cut short left in `install_dir`: backups
/// and unpacked files. Call it as Vireo starts.
///
/// On Windows that includes the backup of the console launcher in `bin`, which a terminal that
/// was still running it when the update was done kept from being removed then.
pub fn clear_leftovers(install_dir: &Path) {
    let _ = fs::remove_dir_all(install_dir.join(STAGING_DIR));
    clear_backups(install_dir);
    if cfg!(windows) {
        clear_backups(&install_dir.join(LAUNCHER_DIR));
    }
}

/// Removes the backups of files that were replaced, directly in `dir`.
fn clear_backups(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.to_string_lossy().ends_with(BACKUP_SUFFIX) {
            let _ = remove_any(&path);
        }
    }
}

/// Removes the downloads of versions that are not newer than `current` from
/// `downloads` (see [`crate::download_dir`]): once a copy runs a version, the
/// files that brought it there are of no use. A folder that is not named like
/// a version is left alone. Call it as Vireo starts.
pub fn clear_old_downloads(downloads: &Path, current: &semver::Version) {
    let Ok(entries) = fs::read_dir(downloads) else {
        return;
    };
    for entry in entries.flatten() {
        let older = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<semver::Version>().ok())
            .is_some_and(|version| version <= *current);
        if older {
            let _ = remove_any(&entry.path());
        }
    }
}

/// Starts the helper from a copy of the running program, so that the
/// program of the copy itself is free to be replaced, and has it run the
/// plan once this process has quit.
pub fn spawn_helper(plan: &SwapPlan, current_exe: &Path) -> Result<()> {
    let dir = helper_dir();
    vireo_platform::private::make_private_dir(&dir)
        .context(|| format!("could not use {}", dir.display()))?;
    clear_helpers(&dir);
    let id = std::process::id();
    let helper = dir.join(format!("vireo-update-{id}{}", std::env::consts::EXE_SUFFIX));
    fs::copy(current_exe, &helper)
        .context(|| format!("could not copy {} for the update", current_exe.display()))?;
    let plan_file = dir.join(format!("plan-{id}.json"));
    let text = serde_json::to_string_pretty(plan).map_err(|err| Error::Archive(err.to_string()))?;
    // A name that is already taken is not written through: the folder is the
    // person's own, and a plan that is not new is not this one.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&plan_file)
        .and_then(|mut file| io::Write::write_all(&mut file, text.as_bytes()))
        .context(|| format!("could not write {}", plan_file.display()))?;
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
    vireo_platform::private::user_dir("update-helper")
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

/// Lets the child outlive this process, in a process group of its own so
/// that a terminal that closes does not take it along.
#[cfg(not(windows))]
pub(crate) fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    command.process_group(0);
}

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
    wait_until_free(plan.running.as_ref().unwrap_or(&plan.relaunch));
    let outcome = plan.execute();
    if let Err(err) = &outcome {
        warn!("the update failed: {err}");
        if let Some(log) = &plan.log {
            let _ = fs::write(log, format!("{err}\n"));
        }
    }
    // Whether it worked or not, the user gets their editor back.
    if plan.restart {
        let mut command = Command::new(&plan.relaunch);
        command.args(&plan.relaunch_args);
        detach(&mut command);
        if let Err(err) = command.spawn() {
            warn!("could not start {}: {err}", plan.relaunch.display());
        }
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
    use std::fs::File;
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

    fn make_tar_gz(path: &Path, files: &[(&str, &str)]) {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            File::create(path).expect("a file"),
            flate2::Compression::fast(),
        ));
        for (name, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut header, name, text.as_bytes())
                .expect("an entry");
        }
        tar.into_inner()
            .expect("an encoder")
            .finish()
            .expect("a finished archive");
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
    fn a_copy_without_the_console_launcher_gets_it_and_one_with_it_gets_the_new_one() {
        // A portable copy of an earlier release has no `bin` folder at all.
        let before = setup(
            &[("vireo.exe", "old"), ("vireo.portable", "")],
            &[
                ("vireo.exe", "new"),
                ("bin/vireo.exe", "launcher"),
                ("vireo.portable", ""),
            ],
        );
        prepare(&before).expect("a plan").run().expect("a swap");
        assert_eq!(read(&before.install.join("vireo.exe")), "new");
        assert_eq!(read(&before.install.join("bin/vireo.exe")), "launcher");

        let after = setup(
            &[("vireo.exe", "old"), ("bin/vireo.exe", "old launcher")],
            &[("vireo.exe", "new"), ("bin/vireo.exe", "launcher")],
        );
        prepare(&after).expect("a plan").run().expect("a swap");
        assert_eq!(read(&after.install.join("bin/vireo.exe")), "launcher");
        assert!(!after.install.join("bin/vireo.exe.vireo-old").exists());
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
    fn a_linux_copy_gets_only_the_program_of_the_archive() {
        let root = tempfile::tempdir().expect("a folder");
        let bin = root.path().join("bin");
        copy(&bin, &[("vireo", "old"), ("other-tool", "mine")]);
        let archive = root.path().join("new.tar.gz");
        make_tar_gz(
            &archive,
            &[
                ("Vireo-0.30.0-x86_64-linux/vireo", "new"),
                ("Vireo-0.30.0-x86_64-linux/install.sh", "script"),
                ("Vireo-0.30.0-x86_64-linux/share/vireo.desktop", "entry"),
            ],
        );
        let exe = bin.join("vireo");
        let plan = SwapPlan::prepare_archive(&archive, &exe, None).expect("a plan");
        assert_eq!(plan.relaunch, exe);
        assert_eq!(plan.running, None);
        plan.run().expect("a swap");
        assert_eq!(read(&exe), "new");
        assert_eq!(read(&bin.join("other-tool")), "mine");
        let names: Vec<String> = fs::read_dir(&bin)
            .expect("a folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into()
            })
            .collect();
        assert_eq!(names.len(), 2, "no backup or staging is left: {names:?}");
    }

    #[test]
    fn a_failed_program_swap_puts_the_old_program_back() {
        let root = tempfile::tempdir().expect("a folder");
        let bin = root.path().join("bin");
        copy(&bin, &[("vireo", "old")]);
        let archive = root.path().join("new.tar.gz");
        make_tar_gz(&archive, &[("Vireo-0.30.0/vireo", "new")]);
        let exe = bin.join("vireo");
        let plan = SwapPlan::prepare_archive(&archive, &exe, None).expect("a plan");
        let mut steps = plan.steps().expect("steps");
        // The program is in place when a later move fails.
        steps.push(Step::Place {
            from: plan.staged_dir.join("missing"),
            to: bin.join("missing"),
        });
        assert!(apply_all(&steps).is_err());
        assert_eq!(read(&exe), "old");
        assert!(!bin.join("vireo.vireo-old").exists());
        assert_eq!(read(&plan.staged_dir.join("vireo")), "new");
    }

    #[test]
    fn an_archive_without_the_program_changes_nothing() {
        let root = tempfile::tempdir().expect("a folder");
        let bin = root.path().join("bin");
        copy(&bin, &[("vireo", "old")]);
        let archive = root.path().join("new.tar.gz");
        make_tar_gz(&archive, &[("Vireo-0.30.0/README.txt", "hi")]);
        let result = SwapPlan::prepare_archive(&archive, &bin.join("vireo"), None);
        assert!(matches!(result, Err(Error::Archive(_))));
        assert_eq!(read(&bin.join("vireo")), "old");
    }

    /// A program that is running goes on from the file it was started from,
    /// and the one that takes its place is a program that can be run.
    #[cfg(unix)]
    #[test]
    fn a_running_program_is_replaced_in_one_move_and_keeps_its_old_file() {
        use std::io::Read as _;
        use std::os::unix::fs::PermissionsExt as _;

        let root = tempfile::tempdir().expect("a folder");
        let bin = root.path().join("bin");
        copy(&bin, &[("vireo", "old")]);
        let archive = root.path().join("new.tar.gz");
        make_tar_gz(&archive, &[("Vireo-0.30.0/vireo", "new")]);
        let exe = bin.join("vireo");
        let mut running = File::open(&exe).expect("the program");
        let plan = SwapPlan::prepare_archive(&archive, &exe, None).expect("a plan");
        let steps = plan.steps().expect("steps");
        assert!(matches!(steps[0], Step::Backup { .. }));
        plan.run().expect("a swap");
        let mut text = String::new();
        running.read_to_string(&mut text).expect("the old file");
        assert_eq!(text, "old");
        assert_eq!(read(&exe), "new");
        let mode = fs::metadata(&exe).expect("a file").permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    /// A macOS zip: the application, and a README beside it.
    fn bundle_zip(path: &Path, version: &str) {
        make_zip(
            path,
            &[
                ("Vireo.app/Contents/MacOS/vireo", version),
                ("Vireo.app/Contents/Info.plist", version),
                ("README.txt", "how to open it"),
            ],
        );
    }

    struct Applications {
        _root: tempfile::TempDir,
        folder: PathBuf,
        bundle: PathBuf,
        exe: PathBuf,
        zip: PathBuf,
    }

    fn applications(bundle_name: &str) -> Applications {
        let root = tempfile::tempdir().expect("a folder");
        let folder = root.path().join("Applications");
        let bundle = folder.join(bundle_name);
        copy(
            &bundle,
            &[
                ("Contents/MacOS/vireo", "old"),
                ("Contents/Info.plist", "old"),
                ("Contents/Resources/old-only.txt", "old"),
            ],
        );
        copy(&folder, &[("Other.app/Contents/Info.plist", "other")]);
        let zip = root.path().join("new.zip");
        bundle_zip(&zip, "new");
        Applications {
            exe: bundle.join("Contents/MacOS/vireo"),
            _root: root,
            folder,
            bundle,
            zip,
        }
    }

    #[test]
    fn a_bundle_is_replaced_whole_and_keeps_the_name_it_had() {
        let apps = applications("Vireo Work.app");
        let plan =
            SwapPlan::prepare_bundle(&apps.zip, &apps.bundle, &apps.exe, None).expect("a plan");
        assert_eq!(plan.units, Units::Entries);
        assert_eq!(plan.running.as_deref(), Some(apps.exe.as_path()));
        assert_eq!(plan.relaunch_args.last(), Some(&apps.bundle));
        assert_eq!(
            plan.steps().expect("steps"),
            [
                Step::Backup {
                    from: apps.bundle.clone(),
                    to: apps.folder.join("Vireo Work.app.vireo-old"),
                },
                Step::Place {
                    from: plan.staged_dir.join("Vireo Work.app"),
                    to: apps.bundle.clone(),
                },
            ],
            "the README of the zip stays out of the folder"
        );
        plan.run().expect("a swap");
        assert_eq!(read(&apps.exe), "new");
        assert!(!apps.bundle.join("Contents/Resources/old-only.txt").exists());
        assert_eq!(
            read(&apps.folder.join("Other.app/Contents/Info.plist")),
            "other"
        );
        let names: Vec<_> = fs::read_dir(&apps.folder)
            .expect("a folder")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names.len(), 2, "no backup or staging is left: {names:?}");
    }

    #[test]
    fn a_failed_bundle_swap_brings_the_old_application_back() {
        let apps = applications("Vireo.app");
        let plan =
            SwapPlan::prepare_bundle(&apps.zip, &apps.bundle, &apps.exe, None).expect("a plan");
        let mut steps = plan.steps().expect("steps");
        // A last move whose file is not there fails after the application is in.
        steps.push(Step::Place {
            from: plan.staged_dir.join("missing"),
            to: apps.folder.join("missing"),
        });
        assert!(apply_all(&steps).is_err());
        assert_eq!(read(&apps.exe), "old");
        assert!(apps.bundle.join("Contents/Resources/old-only.txt").exists());
        assert!(!apps.folder.join("Vireo.app.vireo-old").exists());
        assert!(plan.staged_dir.join("Vireo.app").is_dir());
    }

    #[test]
    fn a_zip_that_is_not_the_application_is_refused() {
        let apps = applications("Vireo.app");
        let prepare = |files: &[(&str, &str)]| {
            make_zip(&apps.zip, files);
            SwapPlan::prepare_bundle(&apps.zip, &apps.bundle, &apps.exe, None)
        };
        assert!(matches!(
            prepare(&[("README.txt", "hi")]),
            Err(Error::Archive(_))
        ));
        assert!(matches!(
            prepare(&[("Vireo.app/Contents/Info.plist", "x")]),
            Err(Error::Archive(_))
        ));
        assert!(matches!(
            prepare(&[
                ("A.app/Contents/MacOS/vireo", "x"),
                ("B.app/Contents/MacOS/vireo", "x"),
            ]),
            Err(Error::Archive(_))
        ));
        assert_eq!(read(&apps.exe), "old");
        let elsewhere = apps.folder.join("vireo");
        assert!(matches!(
            SwapPlan::prepare_bundle(&apps.zip, &apps.bundle, &elsewhere, None),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn a_plan_survives_the_file_it_travels_in() {
        let plan = SwapPlan {
            install_dir: PathBuf::from("C:/Apps/Vireo"),
            staged_dir: PathBuf::from("C:/Apps/Vireo/.vireo-update"),
            units: Units::Entries,
            running: Some(PathBuf::from("C:/Apps/Vireo/vireo.exe")),
            relaunch: PathBuf::from("C:/Apps/Vireo/vireo.exe"),
            relaunch_args: vec![PathBuf::from("-n")],
            log: Some(PathBuf::from("C:/Users/me/update.log")),
            command: Some(Program {
                path: PathBuf::from("C:/Temp/Setup.exe"),
                args: vec!["/VERYSILENT".to_owned()],
            }),
            restart: false,
        };
        let text = serde_json::to_string(&plan).expect("text");
        assert_eq!(
            serde_json::from_str::<SwapPlan>(&text).expect("a plan"),
            plan
        );
    }

    #[test]
    fn a_plan_that_says_only_what_the_first_helpers_knew_is_read() {
        let text = r#"{
            "install_dir": "C:/Apps/Vireo",
            "staged_dir": "C:/Apps/Vireo/.vireo-update",
            "relaunch": "C:/Apps/Vireo/vireo.exe",
            "log": null
        }"#;
        let plan: SwapPlan = serde_json::from_str(text).expect("a plan");
        assert_eq!(plan.units, Units::Files);
        assert_eq!(plan.running, None);
        assert_eq!(plan.relaunch_args, Vec::<PathBuf>::new());
        assert_eq!(plan.command, None);
        assert!(plan.restart);
    }

    /// A program that ends with `code` after saying `said` on its error output.
    fn exits(code: i32, said: &str) -> Program {
        if cfg!(windows) {
            Program {
                path: PathBuf::from("cmd"),
                args: vec!["/C".into(), format!("echo {said} 1>&2 & exit {code}")],
            }
        } else {
            Program {
                path: PathBuf::from("sh"),
                args: vec!["-c".into(), format!("echo '{said}' >&2; exit {code}")],
            }
        }
    }

    #[test]
    fn a_program_that_fails_says_why_and_one_that_works_is_quiet() {
        run_to_end(&exits(0, "fine")).expect("it works");
        let error = run_to_end(&exits(3, "no space left")).expect_err("it fails");
        assert!(matches!(error, Error::Install(_)), "{error}");
        assert!(error.to_string().contains("no space left"), "{error}");
        let missing = Program {
            path: PathBuf::from("vireo-no-such-installer"),
            args: Vec::new(),
        };
        assert!(run_to_end(&missing).is_err());
    }

    #[test]
    fn the_helper_runs_the_program_of_a_plan_and_reports_a_failure_in_the_log() {
        let dir = tempfile::tempdir().expect("a folder");
        let exe = dir.path().join("vireo.exe");
        fs::write(&exe, "old").expect("a program");
        let log = dir.path().join("update.log");
        let mut plan =
            SwapPlan::run_command(exits(3, "disk full"), &exe, Some(log.clone())).expect("a plan");
        plan.restart = false;
        let file = dir.path().join("plan.json");
        fs::write(&file, serde_json::to_string(&plan).expect("text")).expect("a plan");
        let code = run_helper(&[OsString::from(HELPER_FLAG), file.clone().into_os_string()]);
        assert_eq!(code, Some(1));
        let said = take_failure(&log).expect("a failure");
        assert!(said.contains("disk full"), "{said}");
        // Told once.
        assert_eq!(take_failure(&log), None);
        assert_eq!(read(&exe), "old", "the copy is as it was");

        plan.command = Some(exits(0, "fine"));
        fs::write(&file, serde_json::to_string(&plan).expect("text")).expect("a plan");
        assert_eq!(
            run_helper(&[OsString::from(HELPER_FLAG), file.into_os_string()]),
            Some(0)
        );
        assert_eq!(take_failure(&log), None);
    }

    #[test]
    fn downloads_of_the_version_in_use_and_older_ones_are_cleared() {
        let folder = tempfile::tempdir().expect("a folder");
        for name in ["0.28.0", "0.29.0", "0.30.0", "0.30.0-rc.1", "notes"] {
            copy(&folder.path().join(name), &[("file", "x")]);
        }
        clear_old_downloads(folder.path(), &"0.29.0".parse().expect("a version"));
        let left = |name: &str| folder.path().join(name).exists();
        assert!(!left("0.28.0") && !left("0.29.0"));
        assert!(left("0.30.0") && left("0.30.0-rc.1") && left("notes"));
    }

    #[test]
    fn leftovers_are_cleared() {
        let setup = setup(
            &[("vireo.exe", "x"), ("vireo.exe.vireo-old", "o")],
            &[("vireo.exe", "n")],
        );
        copy(&setup.install, &[("Vireo.app.vireo-old/Contents/a", "o")]);
        fs::create_dir_all(setup.install.join(STAGING_DIR)).expect("a folder");
        clear_leftovers(&setup.install);
        assert!(setup.install.join("vireo.exe").exists());
        assert!(!setup.install.join("vireo.exe.vireo-old").exists());
        assert!(!setup.install.join("Vireo.app.vireo-old").exists());
        assert!(!setup.install.join(STAGING_DIR).exists());
    }

    #[cfg(windows)]
    #[test]
    fn the_backup_of_the_launcher_is_cleared_too() {
        let setup = setup(
            &[("vireo.exe", "x"), ("bin/vireo.exe.vireo-old", "o")],
            &[("vireo.exe", "n")],
        );
        copy(&setup.install, &[("bin/vireo.exe", "launcher")]);
        clear_leftovers(&setup.install);
        assert!(setup.install.join("bin/vireo.exe").exists());
        assert!(!setup.install.join("bin/vireo.exe.vireo-old").exists());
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
