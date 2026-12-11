//! The publishing half of `vireo ext`: making a signing key, adding a
//! release to a registry, withdrawing one, changing the key and checking a
//! registry.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use vireo_update::KeyPair;

use crate::client::Client;
use crate::index::Index;
use crate::location::Location;
use crate::publish::{PublishOptions, publish};
use crate::trust;

/// The commands this module runs, for the usage of `vireo ext`.
pub const COMMANDS: [&str; 5] = ["keygen", "publish", "yank", "rotate-key", "registry"];

const USAGE: &str = "\
Usage: vireo ext <command>

Commands:
  keygen <file>
        Make a signing key for publishing and write it to <file>. Keep the file
        private; the public key it prints goes in the registry's index.
  publish [<folder>] --registry <folder> [--key <file>] [--publisher <name>]
          [--base-url <url>] [--min-vireo <version>] [--notes <text>] [--icon <png|svg>]
        Check and pack the extension, sign the package with the key and add it
        to the registry's index, creating the registry if the folder has none.
  yank <id> <version> --registry <folder> [--reason <text>] [--restore]
        Withdraw a version: it is no longer offered or installed, and people who
        have it are told why. With --restore the version is offered again.
  rotate-key --registry <folder> --old-key <file> --key <file>
        Hand the extensions listed with the old key over to a new one: the old key
        signs a statement that the new key follows it, and the releases are signed
        again. People who installed with the old key accept updates from the new.
  registry check <folder-or-address>
        Read the index and, for a folder, check every package against its
        digest, size and signature.
";

/// The first line of a key file.
const KEY_HEADER: &str = "# Vireo extension signing key. Keep this file private.";

/// Runs one of [`COMMANDS`] with the arguments after `vireo ext` and returns
/// the exit code: 0 on success, 1 when a step failed or the registry has
/// problems, 2 for a mistake in the command line.
pub fn run(args: &[OsString]) -> i32 {
    let args: Vec<String> = args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    execute(&args, &cwd, &mut std::io::stdout(), &mut std::io::stderr())
}

/// [`run`] with explicit streams and working folder.
pub(crate) fn execute(
    args: &[String],
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let outcome = match args.split_first() {
        Some((command, rest)) if command == "keygen" => keygen(rest, cwd, out),
        Some((command, rest)) if command == "publish" => publish_command(rest, cwd, out),
        Some((command, rest)) if command == "yank" => yank_command(rest, cwd, out),
        Some((command, rest)) if command == "rotate-key" => rotate_key_command(rest, cwd, out),
        Some((command, rest)) if command == "registry" => registry(rest, cwd, out),
        _ => Err(Failure::Usage(String::new())),
    };
    match outcome {
        Ok(code) => code,
        Err(Failure::Usage(message)) => {
            if !message.is_empty() {
                let _ = writeln!(err, "vireo ext: {message}\n");
            }
            let _ = write!(err, "{USAGE}");
            2
        }
        Err(Failure::Failed(message)) => {
            let _ = writeln!(err, "{message}");
            1
        }
    }
}

enum Failure {
    Usage(String),
    Failed(String),
}

type Outcome = Result<i32, Failure>;

#[expect(clippy::needless_pass_by_value, reason = "it is passed to `map_err`")]
fn failed(error: impl ToString) -> Failure {
    Failure::Failed(error.to_string())
}

/// The options with a value and the positional arguments of one command.
struct Parsed {
    positional: Vec<String>,
    options: Vec<(String, String)>,
    switches: Vec<String>,
}

impl Parsed {
    /// Reads `args`: `known` are the options that take a value, `switches`
    /// the ones that stand alone.
    fn parse(args: &[String], known: &[&str], switches: &[&str]) -> Result<Self, Failure> {
        let mut parsed = Self {
            positional: Vec::new(),
            options: Vec::new(),
            switches: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if !arg.starts_with("--") {
                parsed.positional.push(arg.clone());
            } else if switches.contains(&arg.as_str()) {
                parsed.switches.push(arg.clone());
            } else if known.contains(&arg.as_str()) {
                let value = args
                    .next()
                    .ok_or_else(|| Failure::Usage(format!("{arg} needs a value")))?;
                parsed.options.push((arg.clone(), value.clone()));
            } else {
                return Err(Failure::Usage(format!("unknown option {arg}")));
            }
        }
        Ok(parsed)
    }

    fn switch(&self, name: &str) -> bool {
        self.switches.iter().any(|switch| switch == name)
    }

    fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(option, _)| option == name)
            .map(|(_, value)| value.as_str())
    }
}

fn keygen(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &[], &[])?;
    let [file] = parsed.positional.as_slice() else {
        return Err(Failure::Usage("keygen takes one file".into()));
    };
    let path = cwd.join(file);
    if path.exists() {
        return Err(failed(format!(
            "{} already exists; a key is never overwritten",
            path.display()
        )));
    }
    let keys = KeyPair::generate().map_err(failed)?;
    let text = format!("{KEY_HEADER}\n{}\n", keys.seed_hex());
    write_private(&path, &text).map_err(failed)?;
    let _ = writeln!(
        out,
        "Wrote the signing key to {}. Keep it private and backed up: whoever has it can publish \
         as you, and a lost key cannot be replaced for extensions that were installed with it.\n\n\
         Public key: {}",
        path.display(),
        keys.public().to_hex()
    );
    Ok(0)
}

/// Writes `text` to a new file only its owner can read, where the system can
/// tell.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(text.as_bytes())
}

/// Reads a key file made by `keygen`: its first line that is not a comment
/// holds the key.
fn read_key(path: &Path) -> Result<KeyPair, Failure> {
    let text =
        fs::read_to_string(path).map_err(|error| failed(format!("{}: {error}", path.display())))?;
    let seed = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .unwrap_or_default();
    KeyPair::from_seed_hex(seed).map_err(|_| {
        failed(format!(
            "{} is not a signing key; make one with `vireo ext keygen`",
            path.display()
        ))
    })
}

fn publish_command(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(
        args,
        &[
            "--registry",
            "--key",
            "--publisher",
            "--base-url",
            "--min-vireo",
            "--notes",
            "--icon",
        ],
        &[],
    )?;
    let folder = match parsed.positional.as_slice() {
        [] => cwd.to_owned(),
        [folder] => cwd.join(folder),
        _ => return Err(Failure::Usage("expected at most one folder".into())),
    };
    let registry = parsed
        .option("--registry")
        .ok_or_else(|| Failure::Usage("--registry <folder> is needed".into()))?;
    let key = parsed
        .option("--key")
        .map(|file| read_key(&cwd.join(file)))
        .transpose()?;
    let options = PublishOptions {
        folder,
        registry: cwd.join(registry),
        key,
        publisher: parsed.option("--publisher").map(str::to_owned),
        base_url: parsed.option("--base-url").map(str::to_owned),
        min_vireo: parsed.option("--min-vireo").map(str::to_owned),
        notes: parsed.option("--notes").map(str::to_owned),
        icon: parsed.option("--icon").map(|file| cwd.join(file)),
    };
    match publish(&options) {
        Ok(published) => {
            for warning in &published.warnings {
                let _ = writeln!(out, "{warning}");
            }
            let _ = writeln!(
                out,
                "Published {} {} ({} KiB, {}) to {}\nsha256 {}",
                published.id,
                published.version,
                published.size.div_ceil(1024),
                if published.signed {
                    "signed"
                } else {
                    "not signed"
                },
                published.index.display(),
                published.sha256
            );
            Ok(0)
        }
        Err(crate::Error::Package(vireo_extensions::PackageError::Invalid(findings))) => {
            for finding in findings {
                let _ = writeln!(out, "{finding}");
            }
            Ok(1)
        }
        Err(error) => Err(failed(error)),
    }
}

fn yank_command(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &["--registry", "--reason"], &["--restore"])?;
    let [id, version] = parsed.positional.as_slice() else {
        return Err(Failure::Usage("yank takes an id and a version".into()));
    };
    let registry = parsed
        .option("--registry")
        .ok_or_else(|| Failure::Usage("--registry <folder> is needed".into()))?;
    let restore = parsed.switch("--restore");
    if restore && parsed.option("--reason").is_some() {
        return Err(Failure::Usage(
            "--reason goes with withdrawing, not with --restore".into(),
        ));
    }
    let done = crate::maintain::yank(
        &cwd.join(registry),
        id,
        version,
        parsed.option("--reason"),
        restore,
    )
    .map_err(failed)?;
    let _ = writeln!(
        out,
        "{id} {version} is {}{}.",
        if done.withdrawn {
            "withdrawn"
        } else {
            "offered again"
        },
        if done.changed {
            ""
        } else {
            " (the index already said so)"
        }
    );
    Ok(0)
}

fn rotate_key_command(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &["--registry", "--old-key", "--key"], &[])?;
    if !parsed.positional.is_empty() {
        return Err(Failure::Usage("rotate-key takes only options".into()));
    }
    let need = |name: &str| {
        parsed
            .option(name)
            .map(|file| cwd.join(file))
            .ok_or_else(|| Failure::Usage(format!("{name} <file> is needed")))
    };
    let registry = parsed
        .option("--registry")
        .ok_or_else(|| Failure::Usage("--registry <folder> is needed".into()))?;
    let old = read_key(&need("--old-key")?)?;
    let new = read_key(&need("--key")?)?;
    let done = crate::maintain::rotate_key(&cwd.join(registry), &old, &new).map_err(failed)?;
    let _ = writeln!(
        out,
        "Handed {} over to the new key {}, and signed {} releases again. Publish with the new \
         key from now on.",
        done.listings.join(", "),
        new.public().to_hex(),
        done.resigned
    );
    Ok(0)
}

fn registry(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Failure::Usage("registry needs a command: check".into()));
    };
    if sub != "check" {
        return Err(Failure::Usage(format!("unknown registry command {sub}")));
    }
    let parsed = Parsed::parse(rest, &[], &[])?;
    let [target] = parsed.positional.as_slice() else {
        return Err(Failure::Usage(
            "registry check takes one folder or address".into(),
        ));
    };
    let location = if cwd.join(target).exists() {
        Location::Disk(cwd.join(target))
    } else {
        Location::parse(target).map_err(failed)?
    };
    let scratch = scratch_dir().map_err(failed)?;
    let client = Client::new(scratch.join("cache"));
    let (index, _) = client.index(&location, Duration::ZERO).map_err(failed)?;
    let _ = fs::remove_dir_all(&scratch);
    let problems = check_index(&index, &location);
    for problem in &problems {
        let _ = writeln!(out, "{problem}");
    }
    let releases: usize = index
        .listings
        .iter()
        .map(|listing| listing.versions.len())
        .sum();
    let _ = writeln!(
        out,
        "{} listings, {releases} versions, {} problems.",
        index.listings.len(),
        problems.len()
    );
    Ok(i32::from(!problems.is_empty()))
}

/// The folder the check keeps what it fetches in: one that is the person's own, since a copy of
/// an index that someone else left there would be what the check reports on. Each check has its
/// own, so checks that run at once do not take each other's files away.
fn scratch_dir() -> std::io::Result<PathBuf> {
    static CHECKS: AtomicU32 = AtomicU32::new(0);
    let dir = vireo_platform::private::user_dir(&format!(
        "registry-check-{}-{}",
        std::process::id(),
        CHECKS.fetch_add(1, Ordering::Relaxed)
    ));
    vireo_platform::private::make_private_dir(&dir)?;
    Ok(dir)
}

/// What is wrong with the registry: listings that are left out and, for a
/// registry on disk, packages that are missing, damaged or badly signed.
fn check_index(index: &Index, location: &Location) -> Vec<String> {
    let mut problems: Vec<String> = index
        .skipped
        .iter()
        .map(|skipped| format!("{}: {}", skipped.id, skipped.reason))
        .collect();
    let Location::Disk(_) = location else {
        return problems;
    };
    for listing in &index.listings {
        for release in &listing.versions {
            let label = format!("{} {}", listing.id, release.version);
            let path = match location.index_file().join(&release.url) {
                Ok(Location::Disk(path)) => path,
                Ok(Location::Web(_)) => continue,
                Err(error) => {
                    problems.push(format!("{label}: {error}"));
                    continue;
                }
            };
            match vireo_update::sha256_file(&path) {
                Err(_) => problems.push(format!("{label}: {} is missing", path.display())),
                Ok(actual) => {
                    if !actual.eq_ignore_ascii_case(&release.sha256) {
                        problems.push(format!("{label}: the package does not match its digest"));
                    } else if fs::metadata(&path).map_or(0, |meta| meta.len()) != release.size {
                        problems.push(format!(
                            "{label}: the package is not {} bytes",
                            release.size
                        ));
                    }
                }
            }
            if trust::verify(listing, release).is_err() {
                problems.push(format!(
                    "{label}: the signature does not match the publisher's key"
                ));
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::tests::extension;

    fn run_in(cwd: &Path, args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = execute(&args, cwd, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).expect("utf-8"),
            String::from_utf8(err).expect("utf-8"),
        )
    }

    #[test]
    fn a_key_is_made_once_and_signs_a_release_that_checks() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (code, out, _) = run_in(dir.path(), &["keygen", "acme.key"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("Public key: "));
        let (code, _, err) = run_in(dir.path(), &["keygen", "acme.key"]);
        assert_eq!(code, 1);
        assert!(err.contains("never overwritten"));

        extension(&dir.path().join("words"), "1.0.0", "\"network\"");
        let (code, out, err) = run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "acme.key",
                "--publisher",
                "Acme",
            ],
        );
        assert_eq!(code, 0, "{out}{err}");
        assert!(out.starts_with("Published acme.words 1.0.0 ("), "{out}");
        assert!(out.contains("signed"));

        let (code, out, _) = run_in(dir.path(), &["registry", "check", "registry"]);
        assert_eq!(code, 0, "{out}");
        assert!(
            out.ends_with("1 listings, 1 versions, 0 problems.\n"),
            "{out}"
        );
    }

    #[test]
    fn a_damaged_package_fails_the_check() {
        let dir = tempfile::tempdir().expect("temp dir");
        run_in(dir.path(), &["keygen", "acme.key"]);
        extension(&dir.path().join("words"), "1.0.0", "");
        run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "acme.key",
                "--publisher",
                "Acme",
            ],
        );
        let package = dir
            .path()
            .join("registry/packages/acme.words-1.0.0.vireoext");
        let mut bytes = fs::read(&package).expect("reads");
        bytes[10] ^= 0xff;
        fs::write(&package, bytes).expect("writes");
        let (code, out, _) = run_in(dir.path(), &["registry", "check", "registry"]);
        assert_eq!(code, 1);
        assert!(out.contains("does not match its digest"), "{out}");
    }

    #[test]
    fn a_publisher_without_a_key_file_is_told_what_to_do() {
        let dir = tempfile::tempdir().expect("temp dir");
        fs::write(dir.path().join("bad.key"), "# nothing\nnot hex\n").expect("writes");
        extension(&dir.path().join("words"), "1.0.0", "");
        let (code, _, err) = run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "bad.key",
            ],
        );
        assert_eq!(code, 1);
        assert!(err.contains("is not a signing key"), "{err}");
    }

    #[test]
    fn mistakes_in_the_command_line_print_the_usage() {
        let dir = tempfile::tempdir().expect("temp dir");
        for args in [
            &[][..],
            &["keygen"],
            &["publish"],
            &["publish", "--wat", "x"],
            &["registry"],
            &["registry", "audit"],
            &["yank", "acme.words"],
            &["yank", "acme.words", "1.0.0"],
            &["rotate-key"],
        ] {
            let (code, _, err) = run_in(dir.path(), args);
            assert_eq!(code, 2, "{args:?}");
            assert!(err.contains("Usage: vireo ext"), "{args:?}: {err}");
        }
    }

    #[test]
    fn a_withdrawn_version_is_listed_with_its_reason() {
        let dir = tempfile::tempdir().expect("temp dir");
        run_in(dir.path(), &["keygen", "acme.key"]);
        extension(&dir.path().join("words"), "1.0.0", "");
        run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "acme.key",
                "--publisher",
                "Acme",
            ],
        );
        let (code, out, err) = run_in(
            dir.path(),
            &[
                "yank",
                "acme.words",
                "1.0.0",
                "--registry",
                "registry",
                "--reason",
                "Deletes files",
            ],
        );
        assert_eq!(code, 0, "{out}{err}");
        assert!(out.contains("is withdrawn"), "{out}");
        let index = fs::read_to_string(dir.path().join("registry/index.json")).expect("reads");
        assert!(index.contains("\"yanked\": true"), "{index}");
        assert!(index.contains("Deletes files"), "{index}");

        let (code, _, err) = run_in(
            dir.path(),
            &["yank", "acme.words", "9.9.9", "--registry", "registry"],
        );
        assert_eq!(code, 1);
        assert!(err.contains("no version 9.9.9"), "{err}");

        let (code, out, _) = run_in(
            dir.path(),
            &[
                "yank",
                "acme.words",
                "1.0.0",
                "--registry",
                "registry",
                "--restore",
            ],
        );
        assert_eq!(code, 0);
        assert!(out.contains("offered again"), "{out}");
    }

    #[test]
    fn a_key_is_handed_over_and_the_registry_still_checks() {
        let dir = tempfile::tempdir().expect("temp dir");
        run_in(dir.path(), &["keygen", "old.key"]);
        run_in(dir.path(), &["keygen", "new.key"]);
        extension(&dir.path().join("words"), "1.0.0", "");
        run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "old.key",
                "--publisher",
                "Acme",
            ],
        );
        // The new key cannot publish before the registry is handed over.
        extension(&dir.path().join("words"), "1.1.0", "");
        let (code, _, err) = run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "new.key",
            ],
        );
        assert_eq!(code, 1);
        assert!(err.contains("rotate-key"), "{err}");

        let (code, out, err) = run_in(
            dir.path(),
            &[
                "rotate-key",
                "--registry",
                "registry",
                "--old-key",
                "old.key",
                "--key",
                "new.key",
            ],
        );
        assert_eq!(code, 0, "{out}{err}");
        let (code, out, _) = run_in(dir.path(), &["registry", "check", "registry"]);
        assert_eq!(code, 0, "{out}");
        let (code, out, err) = run_in(
            dir.path(),
            &[
                "publish",
                "words",
                "--registry",
                "registry",
                "--key",
                "new.key",
            ],
        );
        assert_eq!(code, 0, "{out}{err}");
    }
}
