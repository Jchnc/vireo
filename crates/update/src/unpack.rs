//! Unpacking what an update downloads: the zip of a portable copy or of a
//! macOS application, and the one program of a Linux archive.
//!
//! Nothing here trusts the names in an archive: an entry that would land
//! outside the folder it is unpacked into, or is not where the program is
//! looked for, is refused or ignored.

use std::fs::{self, File};
use std::io;
use std::path::{Component, Path};

use flate2::read::GzDecoder;

use crate::error::{Context as _, Error, Result};

/// The mode of a program anyone may run, which no archive is trusted to say.
const PROGRAM_MODE: u32 = 0o755;

/// Unpacks the zip into `dest`, refusing entries that would land outside it.
/// On Unix each file keeps the mode the zip records for it, so that the
/// program of an application stays one that can be run.
pub(crate) fn unzip(zip: &Path, dest: &Path) -> Result<()> {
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
        drop(out);
        if let Some(mode) = entry.unix_mode() {
            set_mode(&target, mode)?;
        }
    }
    Ok(())
}

/// Unpacks the file `name` of the folder that a `.tar.gz` holds everything
/// in, as `Vireo-0.30.0-x86_64-linux/vireo`, to `dest`, and makes it a
/// program that can be run. The rest of the archive is left alone.
pub(crate) fn untar_program(archive: &Path, name: &str, dest: &Path) -> Result<()> {
    let file = File::open(archive).context(|| format!("could not read {}", archive.display()))?;
    let mut tar = tar::Archive::new(GzDecoder::new(file));
    let entries = tar
        .entries()
        .map_err(|err| Error::Archive(err.to_string()))?;
    for entry in entries {
        let mut entry = entry.map_err(|err| Error::Archive(err.to_string()))?;
        if !entry.header().entry_type().is_file() || !is_program_of_folder(&entry, name) {
            continue;
        }
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir).context(|| format!("could not create {}", dir.display()))?;
        }
        let mut out =
            File::create(dest).context(|| format!("could not write {}", dest.display()))?;
        io::copy(&mut entry, &mut out)
            .context(|| format!("could not unpack {}", dest.display()))?;
        drop(out);
        return make_program(dest);
    }
    Err(Error::Archive(format!("it has no {name}")))
}

/// Whether the entry is `name` directly inside the one folder of the archive.
fn is_program_of_folder<R: io::Read>(entry: &tar::Entry<'_, R>, name: &str) -> bool {
    let Ok(path) = entry.path() else {
        return false;
    };
    let parts: Vec<Component<'_>> = path.components().collect();
    matches!(
        parts.as_slice(),
        [Component::Normal(_), Component::Normal(file)] if *file == name
    )
}

/// Makes the file at `path` one that anyone may run.
pub(crate) fn make_program(path: &Path) -> Result<()> {
    set_mode(path, PROGRAM_MODE)
}

/// Gives the file the permission bits of `mode`, on the systems that have them.
#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
        .context(|| format!("could not set the mode of {}", path.display()))
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "the signature is that of Unix")]
fn set_mode(_: &Path, _: u32) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::io::Write as _;

    use flate2::Compression;
    use flate2::write::GzEncoder;

    use super::*;

    /// A `.tar.gz` of `files`, each a name, its mode and its text.
    fn make_tar_gz(path: &Path, files: &[(&str, u32, &str)]) {
        let mut tar = tar::Builder::new(GzEncoder::new(
            File::create(path).expect("a file"),
            Compression::fast(),
        ));
        for (name, mode, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(*mode);
            header.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut header, name, text.as_bytes())
                .expect("an entry");
        }
        tar.into_inner()
            .expect("an encoder")
            .finish()
            .expect("a finished archive");
    }

    #[test]
    fn the_program_is_taken_from_the_folder_of_the_archive() {
        let dir = tempfile::tempdir().expect("a folder");
        let archive = dir.path().join("a.tar.gz");
        make_tar_gz(
            &archive,
            &[
                ("Vireo-1.0.0-x86_64-linux/install.sh", 0o755, "script"),
                ("Vireo-1.0.0-x86_64-linux/vireo", 0o644, "program"),
                ("Vireo-1.0.0-x86_64-linux/share/vireo", 0o644, "not it"),
            ],
        );
        let out = dir.path().join("staged").join("vireo");
        untar_program(&archive, "vireo", &out).expect("a program");
        assert_eq!(fs::read_to_string(&out).expect("a file"), "program");
        assert_eq!(
            fs::read_dir(out.parent().expect("a parent"))
                .expect("a folder")
                .count(),
            1,
            "only the program is unpacked"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&out).expect("a file").permissions().mode();
            assert_eq!(mode & 0o777, 0o755, "whatever mode the archive says");
        }
    }

    #[test]
    fn an_archive_without_the_program_is_refused() {
        let dir = tempfile::tempdir().expect("a folder");
        let archive = dir.path().join("a.tar.gz");
        make_tar_gz(
            &archive,
            &[
                ("vireo", 0o755, "outside the folder"),
                ("a/b/vireo", 0o755, "too deep"),
                ("a/README.txt", 0o644, "hi"),
            ],
        );
        let out = dir.path().join("vireo");
        assert!(matches!(
            untar_program(&archive, "vireo", &out),
            Err(Error::Archive(_))
        ));
        assert!(!out.exists());
        fs::write(dir.path().join("b.tar.gz"), "not an archive").expect("a file");
        assert!(untar_program(&dir.path().join("b.tar.gz"), "vireo", &out).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_zip_keeps_the_modes_of_its_files() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.zip");
        let mut writer = zip::ZipWriter::new(File::create(&path).expect("a zip"));
        for (name, mode) in [("run", 0o755), ("data", 0o644)] {
            let options = zip::write::SimpleFileOptions::default().unix_permissions(mode);
            writer.start_file(name, options).expect("an entry");
            writer.write_all(b"x").expect("a body");
        }
        writer.finish().expect("a finished zip");
        let out = dir.path().join("out");
        unzip(&path, &out).expect("unpacked");
        let mode = |name: &str| {
            fs::metadata(out.join(name))
                .expect("a file")
                .permissions()
                .mode()
                & 0o777
        };
        assert_eq!(mode("run"), 0o755);
        assert_eq!(mode("data"), 0o644);
    }
}
