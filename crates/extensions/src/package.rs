//! Packing an extension folder into a `.vireoext` file, and installing from
//! a folder or such a file.
//!
//! A `.vireoext` is a zip archive with `extension.toml` at its root. Nothing
//! is installed until it has been unpacked beside the extensions folder and
//! has passed [`check`]; [`prepare`] does that and [`Prepared::commit`] moves
//! the result into place, so a caller can ask the user in between.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::check::{Finding, Severity, check};
use crate::extension::{Extension, load_dir};
use crate::manifest::{MANIFEST_FILE, Manifest};
use crate::schema::SCHEMA_FILE;

/// File name extension of a packaged extension, without the dot.
pub const PACKAGE_EXTENSION: &str = "vireoext";

/// Folder inside the extensions folder where installs are put together.
const STAGING_DIR: &str = ".staging";

/// Most files in one extension.
const MAX_ENTRIES: usize = 4096;

/// Most bytes in one extension, unpacked.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Folders that are never shipped.
const SKIPPED_FOLDERS: [&str; 2] = ["target", "node_modules"];

/// Why packing or installing failed.
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    /// A file or folder could not be read or written.
    #[error("{}: {source}", .path.display())]
    Io {
        /// What failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
    /// The source is not an extension folder or a valid `.vireoext`.
    #[error("{0}")]
    Source(String),
    /// The extension has errors; each is a [`Finding`] with its place.
    #[error("{}", summary(.0))]
    Invalid(Vec<Finding>),
    /// The folder to remove is not an installed extension.
    #[error("{} is not in the extensions folder, so it is not removed", .0.display())]
    NotInstalled(PathBuf),
}

fn summary(findings: &[Finding]) -> String {
    match findings {
        [only] => only.to_string(),
        [first, rest @ ..] => format!("{first} (and {} more)", rest.len()),
        [] => "the extension is not valid".to_owned(),
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> PackageError {
    let path = path.to_owned();
    move |source| PackageError::Io { path, source }
}

/// File name of the package of `manifest`: `<id>-<version>.vireoext`.
pub fn package_name(manifest: &Manifest) -> String {
    format!("{}-{}.{PACKAGE_EXTENSION}", manifest.id, manifest.version)
}

/// Whether `path` is named like a package.
pub fn is_package(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(PACKAGE_EXTENSION))
}

/// The files of the extension in `dir` that are shipped, relative to it and
/// sorted: everything but hidden entries, build folders, symbolic links,
/// packages and the schema that editors read the manifest by.
pub fn shipped_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    collect(dir, Path::new(""), &mut files)?;
    files.sort();
    Ok(files)
}

fn collect(root: &Path, relative: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if name_text.starts_with('.') {
            continue;
        }
        let path = relative.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !SKIPPED_FOLDERS.contains(&&*name_text) {
                collect(root, &path, files)?;
            }
        } else if kind.is_file() && !is_package(&path) && path != Path::new(SCHEMA_FILE) {
            files.push(path);
        }
    }
    Ok(())
}

/// Checks the extension in `dir` and writes it to `output` as a package.
/// Returns the checked extension and the warnings; errors stop the packing.
pub fn pack(dir: &Path, output: &Path) -> Result<(Extension, Vec<Finding>), PackageError> {
    let report = check(dir);
    let Some(extension) = report.extension.clone().filter(|_| report.is_ok()) else {
        return Err(PackageError::Invalid(errors_of(report.findings)));
    };
    let files = shipped_files(dir).map_err(io_error(dir))?;
    ensure_size(dir, &files)?;

    let file = File::create(output).map_err(io_error(output))?;
    let mut zip = ZipWriter::new(io::BufWriter::new(file));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for relative in &files {
        let name = relative.to_string_lossy().replace('\\', "/");
        zip.start_file(name, options)
            .map_err(|error| PackageError::Source(error.to_string()))?;
        let mut source = File::open(dir.join(relative)).map_err(io_error(relative))?;
        io::copy(&mut source, &mut zip).map_err(io_error(output))?;
    }
    zip.finish()
        .and_then(|mut writer| writer.flush().map_err(Into::into))
        .map_err(|error| PackageError::Source(error.to_string()))?;
    let warnings = report
        .findings
        .into_iter()
        .filter(|finding| finding.severity == Severity::Warning)
        .collect();
    Ok((extension, warnings))
}

fn errors_of(findings: Vec<Finding>) -> Vec<Finding> {
    findings
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect()
}

fn ensure_size(dir: &Path, files: &[PathBuf]) -> Result<(), PackageError> {
    if files.len() > MAX_ENTRIES {
        return Err(PackageError::Source(format!(
            "the extension has {} files; the limit is {MAX_ENTRIES}",
            files.len()
        )));
    }
    let mut total = 0_u64;
    for relative in files {
        total += fs::metadata(dir.join(relative))
            .map_err(io_error(relative))?
            .len();
    }
    if total > MAX_BYTES {
        return Err(too_large());
    }
    Ok(())
}

fn too_large() -> PackageError {
    PackageError::Source(format!(
        "the extension is larger than {} MiB",
        MAX_BYTES / (1024 * 1024)
    ))
}

/// An extension that was unpacked and checked, waiting to be installed.
///
/// Dropping it discards what was unpacked.
#[derive(Debug)]
pub struct Prepared {
    extension: Extension,
    warnings: Vec<Finding>,
    replaces: Option<Extension>,
    extensions_dir: PathBuf,
    /// The folder under [`STAGING_DIR`] that holds the unpacked files.
    work: PathBuf,
}

impl Prepared {
    /// The manifest of what is about to be installed.
    pub fn manifest(&self) -> &Manifest {
        &self.extension.manifest
    }

    /// The unpacked extension, still in its staging folder.
    pub fn extension(&self) -> &Extension {
        &self.extension
    }

    /// Findings that do not stop the install.
    pub fn warnings(&self) -> &[Finding] {
        &self.warnings
    }

    /// The installed extension with the same id that this one replaces.
    pub fn replaces(&self) -> Option<&Extension> {
        self.replaces.as_ref()
    }

    /// Moves the extension into the extensions folder, replacing an
    /// installed one with the same id, and returns it as installed.
    pub fn commit(self) -> Result<Extension, PackageError> {
        self.install(None)
    }

    /// Like [`Prepared::commit`], and the folder of the extension it
    /// replaces is moved to `keep` instead of being deleted, taking the place
    /// of what was there. `keep` has to be on the same disk.
    pub fn commit_keeping(self, keep: &Path) -> Result<Extension, PackageError> {
        self.install(Some(keep))
    }

    fn install(self, keep: Option<&Path>) -> Result<Extension, PackageError> {
        let target = self.replaces.as_ref().map_or_else(
            || self.extensions_dir.join(&self.manifest().id),
            |old| old.dir.clone(),
        );
        let backup = keep.map_or_else(|| self.work.join("previous"), Path::to_owned);
        let moved_old = target.exists();
        if moved_old {
            if keep.is_some() {
                if let Some(parent) = backup.parent() {
                    fs::create_dir_all(parent).map_err(io_error(parent))?;
                }
                if backup.exists() {
                    fs::remove_dir_all(&backup).map_err(io_error(&backup))?;
                }
            }
            fs::rename(&target, &backup).map_err(io_error(&target))?;
        }
        if let Err(source) = fs::rename(self.work.join("extension"), &target) {
            if moved_old {
                let _ = fs::rename(&backup, &target);
            }
            return Err(PackageError::Io {
                path: target,
                source,
            });
        }
        Extension::load(&target).map_err(|error| PackageError::Source(error.to_string()))
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.work);
        // Removes the staging folder too once nothing else is being put together.
        let _ = fs::remove_dir(self.extensions_dir.join(STAGING_DIR));
    }
}

/// Unpacks `source`, a folder or a `.vireoext` file, beside `extensions_dir`
/// and checks it. Nothing in `extensions_dir` changes until
/// [`Prepared::commit`].
pub fn prepare(source: &Path, extensions_dir: &Path) -> Result<Prepared, PackageError> {
    let work = extensions_dir.join(STAGING_DIR).join(unique_name());
    let unpacked = work.join("extension");
    fs::create_dir_all(&unpacked).map_err(io_error(&unpacked))?;
    // From here on, dropping `guard` cleans up whatever failed.
    let guard = Cleanup(Some(work.clone()));

    if source.is_dir() {
        copy_folder(source, &unpacked)?;
    } else {
        unpack(source, &unpacked)?;
    }
    let report = check(&unpacked);
    let Some(extension) = report.extension.clone().filter(|_| report.is_ok()) else {
        return Err(PackageError::Invalid(errors_of(report.findings)));
    };
    let (installed, _) = load_dir(extensions_dir);
    let replaces = installed
        .into_iter()
        .find(|installed| installed.manifest.id == extension.manifest.id);
    guard.keep();
    Ok(Prepared {
        warnings: report
            .findings
            .into_iter()
            .filter(|finding| finding.severity == Severity::Warning)
            .collect(),
        extension,
        replaces,
        extensions_dir: extensions_dir.to_owned(),
        work,
    })
}

/// Removes a folder on drop unless told to keep it.
struct Cleanup(Option<PathBuf>);

impl Cleanup {
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(&path);
            if let Some(staging) = path.parent() {
                let _ = fs::remove_dir(staging);
            }
        }
    }
}

fn unique_name() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{}-{nanos:x}", std::process::id())
}

fn copy_folder(source: &Path, dest: &Path) -> Result<(), PackageError> {
    if !source.join(MANIFEST_FILE).is_file() {
        return Err(PackageError::Source(format!(
            "{} has no {MANIFEST_FILE}; choose the folder that contains it",
            source.display()
        )));
    }
    let files = shipped_files(source).map_err(io_error(source))?;
    ensure_size(source, &files)?;
    for relative in &files {
        let target = dest.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io_error(parent))?;
        }
        fs::copy(source.join(relative), &target).map_err(io_error(&target))?;
    }
    Ok(())
}

fn unpack(archive: &Path, dest: &Path) -> Result<(), PackageError> {
    let invalid = |reason: &str| {
        PackageError::Source(format!(
            "{} is not a valid .{PACKAGE_EXTENSION} file: {reason}",
            archive.display()
        ))
    };
    let file = File::open(archive).map_err(io_error(archive))?;
    let mut zip = ZipArchive::new(file).map_err(|error| invalid(&error.to_string()))?;
    if zip.len() > MAX_ENTRIES {
        return Err(invalid(&format!("it has more than {MAX_ENTRIES} files")));
    }
    let mut remaining = MAX_BYTES;
    let mut nested_manifest = None;
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| invalid(&error.to_string()))?;
        let name = entry
            .name()
            .map_or_else(|_| String::from("?"), std::borrow::Cow::into_owned);
        let Some(relative) = entry.enclosed_name() else {
            return Err(invalid(&format!(
                "`{name}` is outside the extension folder"
            )));
        };
        if entry.is_symlink() {
            return Err(invalid(&format!("`{name}` is a symbolic link")));
        }
        if relative
            .file_name()
            .is_some_and(|name| name == MANIFEST_FILE)
            && relative.components().count() > 1
        {
            nested_manifest = Some(relative.clone());
        }
        let target = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(io_error(&target))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io_error(parent))?;
        }
        let mut out = File::create(&target).map_err(io_error(&target))?;
        // The declared size cannot be trusted, so the copy itself is capped.
        let copied = io::copy(&mut entry.by_ref().take(remaining + 1), &mut out)
            .map_err(io_error(&target))?;
        if copied > remaining {
            return Err(too_large());
        }
        remaining -= copied;
    }
    if !dest.join(MANIFEST_FILE).is_file() {
        return Err(match nested_manifest {
            Some(path) => invalid(&format!(
                "{MANIFEST_FILE} must be at the root, but it is at `{}`",
                path.display().to_string().replace('\\', "/")
            )),
            None => invalid(&format!("it has no {MANIFEST_FILE} at its root")),
        });
    }
    Ok(())
}

/// Removes the installed extension in `folder`. Only folders directly inside
/// `extensions_dir` are removed; an extension loaded from somewhere else is
/// the user's own folder and is left alone.
pub fn uninstall(extensions_dir: &Path, folder: &Path) -> Result<(), PackageError> {
    let inside = folder.parent().is_some_and(|parent| {
        match (fs::canonicalize(parent), fs::canonicalize(extensions_dir)) {
            (Ok(parent), Ok(root)) => parent == root,
            _ => false,
        }
    });
    if !inside {
        return Err(PackageError::NotInstalled(folder.to_owned()));
    }
    fs::remove_dir_all(folder).map_err(io_error(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("creates");
        fs::write(path, text).expect("writes");
    }

    fn sample(dir: &Path, version: &str) {
        write(
            dir,
            MANIFEST_FILE,
            &format!(
                "id = \"acme.words\"\nname = \"Words\"\nversion = \"{version}\"\nmain = \"init.luau\"\n"
            ),
        );
        write(dir, "init.luau", "print('hi')\n");
        write(dir, "README.md", "# Words\n");
    }

    #[test]
    fn a_packed_extension_installs_and_replaces_its_older_self() {
        let work = tempfile::tempdir().expect("temp dir");
        let source = work.path().join("source");
        sample(&source, "1.0.0");
        write(&source, ".git/config", "ignored");
        write(&source, "target/big.bin", "ignored");
        write(&source, SCHEMA_FILE, "{}");
        write(&source, "docs/extension.schema.json", "{}");
        let package = work.path().join("words.vireoext");
        let (packed, warnings) = pack(&source, &package).expect("packs");
        assert_eq!(packed.manifest.id, "acme.words");
        assert_eq!(warnings, []);
        assert_eq!(package_name(&packed.manifest), "acme.words-1.0.0.vireoext");

        let extensions = work.path().join("extensions");
        let prepared = prepare(&package, &extensions).expect("prepares");
        assert!(prepared.replaces().is_none());
        assert!(!extensions.join("acme.words").exists());
        let installed = prepared.commit().expect("commits");
        assert_eq!(installed.dir, extensions.join("acme.words"));
        assert!(installed.dir.join("init.luau").is_file());
        assert!(!installed.dir.join(".git").exists());
        assert!(!installed.dir.join("target").exists());
        // The schema beside the manifest is for editors; one deeper is a file of the extension.
        assert!(!installed.dir.join(SCHEMA_FILE).exists());
        assert!(installed.dir.join("docs").join(SCHEMA_FILE).is_file());
        assert!(!extensions.join(STAGING_DIR).exists());

        let newer = work.path().join("newer");
        sample(&newer, "1.1.0");
        let prepared = prepare(&newer, &extensions).expect("prepares a folder");
        assert_eq!(
            prepared.replaces().map(|old| old.manifest.version.as_str()),
            Some("1.0.0")
        );
        let installed = prepared.commit().expect("commits");
        assert_eq!(installed.manifest.version, "1.1.0");
        assert_eq!(load_dir(&extensions).0.len(), 1);
    }

    #[test]
    fn a_discarded_install_leaves_nothing_behind() {
        let work = tempfile::tempdir().expect("temp dir");
        let source = work.path().join("source");
        sample(&source, "1.0.0");
        let extensions = work.path().join("extensions");
        drop(prepare(&source, &extensions).expect("prepares"));
        assert_eq!(fs::read_dir(&extensions).expect("reads").count(), 0);
    }

    #[test]
    fn an_invalid_extension_is_refused_with_its_findings() {
        let work = tempfile::tempdir().expect("temp dir");
        let source = work.path().join("source");
        sample(&source, "1.0.0");
        write(&source, "init.luau", "local x = = 1\n");
        let extensions = work.path().join("extensions");
        let error = prepare(&source, &extensions).expect_err("refused");
        assert!(error.to_string().starts_with("init.luau:1: error: "));
        assert_eq!(fs::read_dir(&extensions).expect("reads").count(), 0);
        let package = work.path().join("bad.vireoext");
        assert!(matches!(
            pack(&source, &package),
            Err(PackageError::Invalid(_))
        ));
    }

    #[test]
    fn archives_that_are_not_extensions_are_refused() {
        let work = tempfile::tempdir().expect("temp dir");
        let extensions = work.path().join("extensions");
        let text = work.path().join("not.vireoext");
        fs::write(&text, "plain text").expect("writes");
        let error = prepare(&text, &extensions).expect_err("refused");
        assert!(error.to_string().contains("is not a valid .vireoext file"));

        let nested = work.path().join("nested.vireoext");
        let mut zip = ZipWriter::new(File::create(&nested).expect("creates"));
        zip.start_file("words/extension.toml", SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(b"id = 'x'").expect("writes");
        zip.finish().expect("finishes");
        let error = prepare(&nested, &extensions).expect_err("refused");
        assert!(error.to_string().contains("must be at the root"));
        assert!(error.to_string().contains("words/extension.toml"));
    }

    #[test]
    fn entries_cannot_leave_the_extension_folder() {
        let work = tempfile::tempdir().expect("temp dir");
        let evil = work.path().join("evil.vireoext");
        let mut zip = ZipWriter::new(File::create(&evil).expect("creates"));
        zip.start_file("../outside.txt", SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(b"x").expect("writes");
        zip.finish().expect("finishes");
        let extensions = work.path().join("extensions");
        let error = prepare(&evil, &extensions).expect_err("refused");
        assert!(error.to_string().contains("outside the extension folder"));
        assert!(!work.path().join("outside.txt").exists());
    }

    #[test]
    fn a_folder_without_a_manifest_says_so() {
        let work = tempfile::tempdir().expect("temp dir");
        let error = prepare(work.path(), &work.path().join("extensions")).expect_err("refused");
        assert!(error.to_string().contains("has no extension.toml"));
    }

    #[test]
    fn only_installed_extensions_are_removed() {
        let work = tempfile::tempdir().expect("temp dir");
        let extensions = work.path().join("extensions");
        let installed = work.path().join("installed");
        sample(&installed, "1.0.0");
        let installed = prepare(&installed, &extensions)
            .expect("prepares")
            .commit()
            .expect("commits");
        let elsewhere = work.path().join("mine");
        sample(&elsewhere, "1.0.0");
        let outside = Extension::load(&elsewhere).expect("loads");
        assert!(matches!(
            uninstall(&extensions, &outside.dir),
            Err(PackageError::NotInstalled(_))
        ));
        assert!(elsewhere.join(MANIFEST_FILE).is_file());
        uninstall(&extensions, &installed.dir).expect("removes");
        assert!(!installed.dir.exists());
    }
}
