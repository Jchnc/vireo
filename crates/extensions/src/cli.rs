//! The `vireo ext` command line: creating, checking and packing extensions.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::build_grammar;
use crate::check::{Report, check};
use crate::package::{PackageError, pack, package_name};
use crate::scaffold::{Template, scaffold};

const USAGE: &str = "\
Usage: vireo ext <command>

Commands:
  new <name> [--template command|theme|view|page|language] [--dir <folder>]
        Create an extension in a new folder (default: the current folder).
  check [<folder>]
        Validate the manifest and the syntax of every script, with file and line.
  pack [<folder>] [--out <file>]
        Check the extension and build <id>-<version>.vireoext.
  build-grammar <grammar-folder> [<extension-folder>] [--language <name>]
        Build a language's tree-sitter grammar to WebAssembly with the tree-sitter
        command line tool, into the file the manifest names, then check the extension.
  keygen, publish, yank, rotate-key, registry check
        Sign and publish releases to a registry of extensions; see
        `vireo ext publish` and docs/extensions/publishing.md.
";

/// Runs `vireo ext <args>` and returns the exit code: 0 on success, 1 when
/// the extension has errors or a step failed, 2 for a mistake in the command
/// line. Output goes to the process's standard streams.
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
        Some((command, rest)) if command == "new" => new(rest, cwd, out),
        Some((command, rest)) if command == "check" => check_command(rest, cwd, out),
        Some((command, rest)) if command == "pack" => pack_command(rest, cwd, out),
        Some((command, rest)) if command == "build-grammar" => {
            build_grammar_command(rest, cwd, out)
        }
        Some((flag, _)) if flag == "--help" || flag == "-h" || flag == "help" => {
            let _ = write!(out, "{USAGE}");
            return 0;
        }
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
            if !message.is_empty() {
                let _ = writeln!(err, "{message}");
            }
            1
        }
    }
}

enum Failure {
    Usage(String),
    Failed(String),
}

type Outcome = Result<i32, Failure>;

/// Options and positional arguments of one command.
struct Parsed {
    positional: Vec<String>,
    options: Vec<(String, String)>,
}

impl Parsed {
    fn parse(args: &[String], known: &[&str]) -> Result<Self, Failure> {
        let mut parsed = Self {
            positional: Vec::new(),
            options: Vec::new(),
        };
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if !arg.starts_with("--") {
                parsed.positional.push(arg.clone());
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

    fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(option, _)| option == name)
            .map(|(_, value)| value.as_str())
    }
}

fn new(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &["--template", "--dir"])?;
    let [name] = parsed.positional.as_slice() else {
        return Err(Failure::Usage("new takes one name".into()));
    };
    let template = parsed
        .option("--template")
        .map_or(Ok(Template::default()), str::parse)
        .map_err(Failure::Usage)?;
    let parent = parsed
        .option("--dir")
        .map_or_else(|| cwd.to_owned(), |dir| cwd.join(dir));
    let made = scaffold(&parent, name, template).map_err(|e| Failure::Failed(e.to_string()))?;
    let _ = writeln!(
        out,
        "Created {} in {}\n\nEdit {}, then load the folder with \"Extensions: Develop Extension \
         from Folder...\" in Vireo.\nCheck it with `vireo ext check` and package it with \
         `vireo ext pack`.",
        made.id,
        made.dir.display(),
        made.entry
            .strip_prefix(&made.dir)
            .unwrap_or(&made.entry)
            .display()
    );
    Ok(0)
}

fn check_command(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &[])?;
    let dir = folder_argument(&parsed, cwd)?;
    let report = check(&dir);
    print_report(&report, out);
    Ok(i32::from(!report.is_ok()))
}

fn pack_command(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &["--out"])?;
    let dir = folder_argument(&parsed, cwd)?;
    // The name comes from the manifest, so it is read before packing.
    let report = check(&dir);
    let Some(extension) = report.extension.as_ref().filter(|_| report.is_ok()) else {
        print_report(&report, out);
        return Ok(1);
    };
    let output = parsed.option("--out").map_or_else(
        || cwd.join(package_name(&extension.manifest)),
        |file| cwd.join(file),
    );
    match pack(&dir, &output) {
        Ok((extension, warnings)) => {
            for warning in &warnings {
                let _ = writeln!(out, "{warning}");
            }
            let size = std::fs::metadata(&output).map_or(0, |metadata| metadata.len());
            let _ = writeln!(
                out,
                "Packed {} {} into {} ({} KiB)",
                extension.manifest.name,
                extension.manifest.version,
                output.display(),
                size.div_ceil(1024)
            );
            Ok(0)
        }
        Err(PackageError::Invalid(findings)) => {
            for finding in findings {
                let _ = writeln!(out, "{finding}");
            }
            Ok(1)
        }
        Err(error) => Err(Failure::Failed(error.to_string())),
    }
}

fn build_grammar_command(args: &[String], cwd: &Path, out: &mut dyn Write) -> Outcome {
    let parsed = Parsed::parse(args, &["--language"])?;
    let (grammar, dir) = match parsed.positional.as_slice() {
        [grammar] => (cwd.join(grammar), cwd.to_owned()),
        [grammar, extension] => (cwd.join(grammar), cwd.join(extension)),
        _ => {
            return Err(Failure::Usage(
                "build-grammar takes the folder of the grammar and, optionally, the extension's"
                    .into(),
            ));
        }
    };
    let target =
        build_grammar::target(&dir, parsed.option("--language")).map_err(Failure::Failed)?;
    let tool = build_grammar::find_tool(&build_grammar::path_dirs())
        .ok_or_else(|| Failure::Failed(format!("vireo ext: {}", build_grammar::MISSING)))?;
    let _ = writeln!(
        out,
        "Building the grammar of {} into {}",
        target.language,
        target.wasm.display()
    );
    build_grammar::build(&tool, &grammar, &target).map_err(Failure::Failed)?;
    let report = check(&dir);
    print_report(&report, out);
    Ok(i32::from(!report.is_ok()))
}

fn folder_argument(parsed: &Parsed, cwd: &Path) -> Result<PathBuf, Failure> {
    match parsed.positional.as_slice() {
        [] => Ok(cwd.to_owned()),
        [folder] => Ok(cwd.join(folder)),
        _ => Err(Failure::Usage("expected at most one folder".into())),
    }
}

fn print_report(report: &Report, out: &mut dyn Write) {
    for finding in &report.findings {
        let _ = writeln!(out, "{finding}");
    }
    let (errors, warnings) = (report.errors(), report.warnings());
    let plural =
        |count: usize, word: &str| format!("{count} {word}{}", if count == 1 { "" } else { "s" });
    match (&report.extension, errors) {
        (Some(extension), 0) if warnings == 0 => {
            let _ = writeln!(
                out,
                "{} {} is valid.",
                extension.manifest.name, extension.manifest.version
            );
        }
        (Some(extension), 0) => {
            let _ = writeln!(
                out,
                "{} {} is valid, with {}.",
                extension.manifest.name,
                extension.manifest.version,
                plural(warnings, "warning")
            );
        }
        _ => {
            let _ = writeln!(
                out,
                "{}, {}.",
                plural(errors, "error"),
                plural(warnings, "warning")
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
    fn a_new_extension_checks_and_packs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (code, out, _) = run_in(dir.path(), &["new", "acme.hello", "--template", "command"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("Created acme.hello in "));

        let hello = dir.path().join("hello");
        let (code, out, _) = run_in(&hello, &["check"]);
        assert_eq!(code, 0);
        assert_eq!(out, "Hello 0.1.0 is valid.\n");

        let (code, out, _) = run_in(&hello, &["pack"]);
        assert_eq!(code, 0, "{out}");
        assert!(hello.join("acme.hello-0.1.0.vireoext").is_file());
        assert!(out.starts_with("Packed Hello 0.1.0 into "));
    }

    #[test]
    fn check_prints_file_line_and_exits_with_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        run_in(dir.path(), &["new", "acme.hello"]);
        let hello = dir.path().join("hello");
        fs::write(hello.join("init.luau"), "local a = 1\nlocal = \n").expect("writes");
        let (code, out, _) = run_in(dir.path(), &["check", "hello"]);
        assert_eq!(code, 1);
        assert!(out.starts_with("init.luau:2: error: "), "{out}");
        assert!(out.contains("1 error, "));
        let (code, out, _) = run_in(&hello, &["pack"]);
        assert_eq!(code, 1);
        assert!(out.starts_with("init.luau:2: error: "), "{out}");
        assert!(!hello.join("acme.hello-0.1.0.vireoext").exists());
    }

    #[test]
    fn mistakes_in_the_command_line_print_the_usage() {
        let dir = tempfile::tempdir().expect("temp dir");
        for args in [
            &[][..],
            &["frobnicate"],
            &["new"],
            &["new", "a", "b"],
            &["new", "a", "--template", "nope"],
            &["build-grammar"],
            &["build-grammar", "a", "b", "c"],
            &["check", "--wat"],
            &["pack", "--out"],
        ] {
            let (code, _, err) = run_in(dir.path(), args);
            assert_eq!(code, 2, "{args:?}");
            assert!(err.contains("Usage: vireo ext"), "{args:?}: {err}");
        }
        let (code, out, _) = run_in(dir.path(), &["--help"]);
        assert_eq!(code, 0);
        assert!(out.contains("Usage: vireo ext"));
    }

    #[test]
    fn creating_over_an_existing_folder_fails_plainly() {
        let dir = tempfile::tempdir().expect("temp dir");
        run_in(dir.path(), &["new", "demo"]);
        let (code, _, err) = run_in(dir.path(), &["new", "demo"]);
        assert_eq!(code, 1);
        assert!(err.contains("already exists and is not empty"));
    }
}
