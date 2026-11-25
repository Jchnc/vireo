//! The formatters a project has installed: `prettier` or `biome` in the `node_modules/.bin` of
//! the folder, or of one above it. They get the text on their standard input and the path of the
//! file, which is how they find their configuration and their ignore files, and answer on their
//! standard output. Nothing is installed or downloaded.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::Error;

/// How long a tool may take before it is given up on.
const TIMEOUT: Duration = Duration::from_secs(20);

/// How far up from a file to look for `node_modules`.
const MAX_LEVELS: usize = 24;

/// A formatter a project may have installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `prettier`.
    Prettier,
    /// `biome`.
    Biome,
}

impl Tool {
    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Self::Prettier => "prettier",
            Self::Biome => "biome",
        }
    }

    /// The arguments that make it format what it reads for the file `path`.
    fn arguments(self, path: &Path) -> Vec<String> {
        let path = path.to_string_lossy().into_owned();
        match self {
            Self::Prettier => vec!["--stdin-filepath".to_owned(), path],
            Self::Biome => vec!["format".to_owned(), format!("--stdin-file-path={path}")],
        }
    }
}

/// An installed tool and the folder it is installed for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// Which tool.
    pub tool: Tool,
    /// The program.
    pub program: PathBuf,
    /// The folder with the `node_modules`, which the tool runs in.
    pub project: PathBuf,
}

/// The `tool` installed for `file`, if the project has it.
pub fn find(tool: Tool, file: &Path) -> Option<Installed> {
    let mut dir = file.parent()?;
    for _ in 0..MAX_LEVELS {
        let bin = dir.join("node_modules").join(".bin");
        let names: &[&str] = if cfg!(windows) {
            &[".cmd", ".exe", ""]
        } else {
            &[""]
        };
        for extension in names {
            let program = bin.join(format!("{}{extension}", tool.name()));
            if program.is_file() {
                return Some(Installed {
                    tool,
                    program,
                    project: dir.to_path_buf(),
                });
            }
        }
        dir = dir.parent()?;
    }
    None
}

/// The text of `file` as the installed tool formats it.
pub fn run(installed: &Installed, file: &Path, text: &str) -> Result<String, Error> {
    let mut command = Command::new(&installed.program);
    command
        .args(installed.tool.arguments(file))
        .current_dir(&installed.project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Keeps a console from flashing.
        command.creation_flags(0x0800_0000);
    }
    let name = installed.tool.name();
    let mut child = command
        .spawn()
        .map_err(|err| Error::External(format!("{name} could not run: {err}")))?;
    let mut stdin = child.stdin.take();
    let input = text.as_bytes().to_vec();
    // Written from a thread of its own, so that a tool that answers before it has read
    // everything cannot block.
    let writer = std::thread::spawn(move || {
        if let Some(stdin) = stdin.as_mut() {
            let _ = stdin.write_all(&input);
        }
    });
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let output = std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(stdout) = stdout.as_mut() {
            let _ = stdout.read_to_end(&mut out);
        }
        out
    });
    let errors = std::thread::spawn(move || {
        let mut err = Vec::new();
        if let Some(stderr) = stderr.as_mut() {
            let _ = stderr.read_to_end(&mut err);
        }
        err
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::External(format!("{name} took too long")));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(err) => return Err(Error::External(format!("{name} failed: {err}"))),
        }
    };
    let _ = writer.join();
    let output = output.join().unwrap_or_default();
    let errors = errors.join().unwrap_or_default();
    if status.success() {
        String::from_utf8(output)
            .map_err(|_| Error::External(format!("{name} did not answer with text")))
    } else {
        Err(Error::External(failure(
            name,
            &String::from_utf8_lossy(&errors),
        )))
    }
}

/// What a tool says went wrong, in a line.
fn failure(name: &str, errors: &str) -> String {
    let line = errors
        .lines()
        .map(|line| line.trim().trim_start_matches("[error]").trim())
        .find(|line| !line.is_empty())
        .unwrap_or("it failed");
    format!("{name}: {line}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_tool_in_the_nearest_node_modules() {
        let dir = tempfile::tempdir().expect("folder");
        let bin = dir.path().join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin).expect("folders");
        let name = if cfg!(windows) {
            "prettier.cmd"
        } else {
            "prettier"
        };
        std::fs::write(bin.join(name), "").expect("file");
        let file = dir.path().join("src").join("deep").join("a.ts");
        let installed = find(Tool::Prettier, &file).expect("found");
        assert_eq!(installed.project, dir.path());
        assert_eq!(installed.program, bin.join(name));
        assert!(find(Tool::Biome, &file).is_none());
    }

    #[test]
    fn says_what_a_tool_complained_about_in_one_line() {
        assert_eq!(
            failure(
                "prettier",
                "\n[error] stdin: SyntaxError: Unexpected token (1:5)\n[error]   1 | x"
            ),
            "prettier: stdin: SyntaxError: Unexpected token (1:5)"
        );
        assert_eq!(failure("biome", ""), "biome: it failed");
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_panic() {
        let installed = Installed {
            tool: Tool::Prettier,
            program: PathBuf::from("this-program-does-not-exist"),
            project: std::env::temp_dir(),
        };
        let err = run(&installed, Path::new("a.js"), "x").expect_err("cannot run");
        assert!(err.to_string().contains("could not run"));
    }
}
