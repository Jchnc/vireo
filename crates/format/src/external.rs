//! The formatters a project or a machine has installed: `prettier` or `biome` in the
//! `node_modules/.bin` of the folder, or of one above it, and the tools of the languages Vireo has
//! no formatter for, such as `rubocop`, `dart` or `ruff`, in the folder of the project or on the
//! `PATH`. They get the text on their standard input and the path of the file, which is how they
//! find their configuration and their ignore files, and answer on their standard output. Nothing
//! is installed or downloaded.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::Error;

/// How long a tool may take before it is given up on.
const TIMEOUT: Duration = Duration::from_secs(20);

/// How far up from a file to look for the tools of its project.
const MAX_LEVELS: usize = 24;

/// What separates what `rubocop` and `standardrb` say about a file from the file, when they write
/// both to the standard output.
const RUBY_SEPARATOR: &str = "====================\n";

/// A formatter a project or a machine may have installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// `prettier`.
    Prettier,
    /// `biome`.
    Biome,
    /// `mago`, which formats PHP.
    Mago,
    /// `php-cs-fixer`.
    PhpCsFixer,
    /// `dart`, which formats Dart.
    Dart,
    /// `rubocop`.
    Rubocop,
    /// `standardrb`.
    Standardrb,
    /// `swift-format`.
    SwiftFormat,
    /// `ruff`, which formats Python.
    Ruff,
    /// `black`.
    Black,
    /// `stylua`, which formats Lua and Luau.
    Stylua,
    /// `shfmt`, which formats shell scripts.
    Shfmt,
}

impl Tool {
    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Self::Prettier => "prettier",
            Self::Biome => "biome",
            Self::Mago => "mago",
            Self::PhpCsFixer => "php-cs-fixer",
            Self::Dart => "dart",
            Self::Rubocop => "rubocop",
            Self::Standardrb => "standardrb",
            Self::SwiftFormat => "swift-format",
            Self::Ruff => "ruff",
            Self::Black => "black",
            Self::Stylua => "stylua",
            Self::Shfmt => "shfmt",
        }
    }

    /// Whether the project keeps it in its `node_modules`; the others are looked for in the
    /// folders of the project that tools are kept in, and then on the `PATH`.
    fn is_node_tool(self) -> bool {
        matches!(self, Self::Prettier | Self::Biome)
    }

    /// Whether running it runs code of the project, as a configuration that is a program does,
    /// so that it is run in a folder that is trusted only.
    pub fn runs_project_code(self) -> bool {
        matches!(
            self,
            Self::Prettier | Self::Biome | Self::PhpCsFixer | Self::Rubocop | Self::Standardrb
        )
    }

    /// The folders of a project, from its root, that the tool may be kept in.
    fn project_bins(self) -> &'static [&'static str] {
        match self {
            Self::Mago | Self::PhpCsFixer => &["vendor/bin"],
            Self::Rubocop | Self::Standardrb => &["bin"],
            Self::Ruff | Self::Black => &[".venv/Scripts", ".venv/bin", "venv/Scripts", "venv/bin"],
            _ => &[],
        }
    }

    /// The arguments that make it format what it reads for the file `path`.
    fn arguments(self, path: &Path) -> Vec<String> {
        let path = path.to_string_lossy().into_owned();
        let args: &[&str] = match self {
            Self::Prettier => return vec!["--stdin-filepath".to_owned(), path],
            Self::Biome => return vec!["format".to_owned(), format!("--stdin-file-path={path}")],
            Self::Mago => &["fmt", "--stdin-input"],
            Self::PhpCsFixer => &[
                "fix",
                "--no-interaction",
                "--using-cache=no",
                "--quiet",
                "-",
            ],
            Self::Rubocop => {
                return [
                    "--stdin",
                    path.as_str(),
                    "-a",
                    "--force-exclusion",
                    "--stderr",
                    "--format",
                    "quiet",
                ]
                .map(str::to_owned)
                .to_vec();
            }
            Self::Standardrb => {
                return ["--stdin", path.as_str(), "--fix"]
                    .map(str::to_owned)
                    .to_vec();
            }
            Self::Dart | Self::SwiftFormat => &["format"],
            Self::Ruff => {
                return ["format", "--stdin-filename", path.as_str(), "-"]
                    .map(str::to_owned)
                    .to_vec();
            }
            Self::Black => {
                return ["--quiet", "--stdin-filename", path.as_str(), "-"]
                    .map(str::to_owned)
                    .to_vec();
            }
            Self::Stylua => {
                return ["--stdin-filepath", path.as_str(), "-"]
                    .map(str::to_owned)
                    .to_vec();
            }
            Self::Shfmt => {
                return ["--filename", path.as_str()].map(str::to_owned).to_vec();
            }
        };
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// Whether the exit status `code` is one the tool formats with: `rubocop` ends with 1 when
    /// what it could not fix is left, though the text it writes is what it fixed.
    fn accepts(self, code: Option<i32>) -> bool {
        match self {
            Self::Rubocop | Self::Standardrb => matches!(code, Some(0 | 1)),
            _ => code == Some(0),
        }
    }

    /// The text a tool answered, without what it says of the file before it.
    fn clean(self, output: String) -> String {
        match self {
            Self::Rubocop | Self::Standardrb => match output.find(RUBY_SEPARATOR) {
                Some(at) if at == 0 || output.as_bytes()[at - 1] == b'\n' => {
                    output[at + RUBY_SEPARATOR.len()..].to_owned()
                }
                _ => output,
            },
            _ => output,
        }
    }
}

/// The tools that format a language, by the name the editor reads it as, the nearest to the
/// project's choice first: for Ruby, `standardrb` when the project has a `.standard.yml`.
pub fn tools_for(language: &str, file: &Path) -> Vec<Tool> {
    match language {
        "PHP" => vec![Tool::Mago, Tool::PhpCsFixer],
        "Dart" => vec![Tool::Dart],
        "Ruby" => {
            if nearest(file, ".standard.yml").is_some() {
                vec![Tool::Standardrb, Tool::Rubocop]
            } else {
                vec![Tool::Rubocop, Tool::Standardrb]
            }
        }
        "Swift" => vec![Tool::SwiftFormat],
        "Python" => vec![Tool::Ruff, Tool::Black],
        "Lua" | "Luau" => vec![Tool::Stylua],
        "Bash" => vec![Tool::Shfmt],
        _ => Vec::new(),
    }
}

/// What to do about a language that a tool could format and none is installed, or `None` for a
/// language with no such tool.
pub fn install_hint(language: &str) -> Option<&'static str> {
    Some(match language {
        "PHP" => "Install mago or php-cs-fixer to format PHP files.",
        "Dart" => "Install the Dart SDK, which has dart format, to format Dart files.",
        "Ruby" => "Install rubocop or standardrb to format Ruby files.",
        "Swift" => "Install swift-format to format Swift files.",
        "Python" => "Install ruff or black to format Python files.",
        "Lua" | "Luau" => "Install stylua to format Lua files.",
        "Bash" => "Install shfmt to format shell scripts.",
        _ => return None,
    })
}

/// The first of `names` that a folder of `file`, or one above it, has as a file.
fn nearest(file: &Path, name: &str) -> Option<PathBuf> {
    let mut dir = file.parent()?;
    for _ in 0..MAX_LEVELS {
        let found = dir.join(name);
        if found.is_file() {
            return Some(found);
        }
        dir = dir.parent()?;
    }
    None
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

/// Where the tools of a project are looked for.
#[derive(Debug, Clone, Copy)]
pub struct Scope<'a> {
    /// The folder of the project the file is in.
    pub root: &'a Path,
    /// Whether the folder is one whose tools may run: what a project keeps in `node_modules`,
    /// `vendor/bin` or a virtual environment is its code, and runs in a trusted folder only.
    pub trusted: bool,
}

impl Scope<'_> {
    /// The folders a tool kept in the project may be in, from the folder of `file` up: the ones up
    /// to the folder of the project, and on to the root of the repository when the project is
    /// inside one, as the packages of a monorepo are. Never above, where a folder is one that the
    /// user neither made nor chose, and other users of the machine may have made it: a tool put
    /// in `C:\node_modules` would run for every project on the machine.
    fn folders<'f>(&self, file: &'f Path) -> Vec<&'f Path> {
        let mut folders: Vec<&Path> = file.ancestors().skip(1).take(MAX_LEVELS).collect();
        let in_project = folders
            .iter()
            .take_while(|folder| folder.starts_with(self.root))
            .count()
            .saturating_sub(1);
        let in_repository = folders
            .iter()
            .position(|folder| folder.join(".git").exists());
        folders.truncate(in_repository.map_or(in_project, |at| at.max(in_project)) + 1);
        folders
    }
}

/// The `tool` installed for `file`: in the project, or, for the tools that are not Node's, on the
/// `PATH`. A tool of the project is looked for only when its folder is trusted.
pub fn find(tool: Tool, file: &Path, scope: Scope<'_>) -> Option<Installed> {
    if tool.is_node_tool() {
        find_in_node_modules(tool, file, scope)
    } else {
        find_in_project_or_path(tool, file, scope)
    }
}

/// The first tool of `language` that is installed for `file`: a tool that runs code of the
/// project is not looked for when the folder is not trusted.
pub fn find_for_language(language: &str, file: &Path, scope: Scope<'_>) -> Option<Installed> {
    tools_for(language, file)
        .into_iter()
        .filter(|tool| scope.trusted || !tool.runs_project_code())
        .find_map(|tool| find(tool, file, scope))
}

/// Where a tool that is not Node's is: in the folders of the project it may be kept in, from the
/// file up, and then on the `PATH`.
fn find_in_project_or_path(tool: Tool, file: &Path, scope: Scope<'_>) -> Option<Installed> {
    let folder = file.parent()?.to_path_buf();
    if scope.trusted {
        for current in scope.folders(file) {
            for bin in tool.project_bins() {
                for extension in executable_extensions() {
                    let program = current
                        .join(bin)
                        .join(format!("{}{extension}", tool.name()));
                    if program.is_file() {
                        return Some(Installed {
                            tool,
                            program,
                            project: folder,
                        });
                    }
                }
            }
        }
    }
    let program = which::which(tool.name()).ok()?;
    Some(Installed {
        tool,
        program,
        project: folder,
    })
}

/// What a program of a tool may be called with at the end, besides nothing.
fn executable_extensions() -> &'static [&'static str] {
    if cfg!(windows) {
        &[".exe", ".cmd", ".bat"]
    } else {
        &[""]
    }
}

fn find_in_node_modules(tool: Tool, file: &Path, scope: Scope<'_>) -> Option<Installed> {
    if !scope.trusted {
        return None;
    }
    for dir in scope.folders(file) {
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
    if installed.tool.accepts(status.code()) {
        String::from_utf8(output)
            .map(|text| installed.tool.clean(text))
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
        let installed = find(Tool::Prettier, &file, trusted(dir.path())).expect("found");
        assert_eq!(installed.project, dir.path());
        assert_eq!(installed.program, bin.join(name));
        assert!(find(Tool::Biome, &file, trusted(dir.path())).is_none());
    }

    /// A trusted folder `root`.
    fn trusted(root: &Path) -> Scope<'_> {
        Scope {
            root,
            trusted: true,
        }
    }

    /// Puts a program called `tool` in the folder `bin` and returns where it is.
    fn install(bin: &Path, tool: &str) -> PathBuf {
        std::fs::create_dir_all(bin).expect("folders");
        let name = if cfg!(windows) {
            format!("{tool}.cmd")
        } else {
            tool.to_owned()
        };
        let program = bin.join(name);
        std::fs::write(&program, "").expect("file");
        program
    }

    #[test]
    fn a_tool_kept_in_a_project_that_is_not_trusted_is_not_run() {
        let dir = tempfile::tempdir().expect("folder");
        let ruff = install(
            &dir.path()
                .join(".venv")
                .join(if cfg!(windows) { "Scripts" } else { "bin" }),
            "ruff",
        );
        let mago = install(&dir.path().join("vendor").join("bin"), "mago");
        let file = dir.path().join("src").join("a.py");
        let restricted = Scope {
            root: dir.path(),
            trusted: false,
        };
        for (tool, program) in [(Tool::Ruff, &ruff), (Tool::Mago, &mago)] {
            let found = find(tool, &file, restricted);
            assert!(
                found.is_none_or(|installed| &installed.program != program),
                "{tool:?}"
            );
            let found = find(tool, &file, trusted(dir.path())).expect("kept in the project");
            assert_eq!(&found.program, program, "{tool:?}");
        }
        // The tools of Node are the project's own, and only a trusted folder has them.
        install(&dir.path().join("node_modules").join(".bin"), "prettier");
        assert!(find(Tool::Prettier, &file, restricted).is_none());
        assert!(find(Tool::Prettier, &file, trusted(dir.path())).is_some());
    }

    #[test]
    fn the_folders_above_the_project_are_not_looked_in() {
        let dir = tempfile::tempdir().expect("folder");
        install(&dir.path().join("node_modules").join(".bin"), "prettier");
        let project = dir.path().join("work").join("app");
        let file = project.join("src").join("a.ts");
        assert!(find(Tool::Prettier, &file, trusted(&project)).is_none());
        // Within the project they are, from the file up.
        install(&project.join("node_modules").join(".bin"), "biome");
        let found = find(Tool::Biome, &file, trusted(&project)).expect("found");
        assert_eq!(found.project, project);
    }

    #[test]
    fn the_packages_of_a_repository_use_the_tools_of_its_root() {
        let dir = tempfile::tempdir().expect("folder");
        std::fs::create_dir(dir.path().join(".git")).expect("repository");
        install(&dir.path().join("node_modules").join(".bin"), "prettier");
        let package = dir.path().join("packages").join("app");
        let file = package.join("src").join("a.ts");
        let found = find(Tool::Prettier, &file, trusted(&package)).expect("found");
        assert_eq!(found.project, dir.path());
        // The folders above the repository are not looked in.
        let outer = tempfile::tempdir().expect("folder");
        install(&outer.path().join("node_modules").join(".bin"), "biome");
        let inner = outer.path().join("repository");
        std::fs::create_dir_all(inner.join(".git")).expect("repository");
        let file = inner.join("a.ts");
        assert!(find(Tool::Biome, &file, trusted(&inner)).is_none());
    }
    #[test]
    fn the_tools_of_the_languages_are_named_by_the_language() {
        let file = Path::new("a.rb");
        assert_eq!(tools_for("PHP", file), [Tool::Mago, Tool::PhpCsFixer]);
        assert_eq!(tools_for("Dart", file), [Tool::Dart]);
        assert_eq!(tools_for("Python", file), [Tool::Ruff, Tool::Black]);
        assert_eq!(tools_for("Luau", file), [Tool::Stylua]);
        assert_eq!(tools_for("Rust", file), Vec::<Tool>::new());
        for language in [
            "PHP", "Dart", "Ruby", "Swift", "Python", "Lua", "Luau", "Bash",
        ] {
            assert!(install_hint(language).is_some(), "{language}");
            assert!(!tools_for(language, file).is_empty(), "{language}");
        }
        assert_eq!(install_hint("Rust"), None);
    }

    #[test]
    fn a_project_that_has_a_standard_file_formats_ruby_with_standard() {
        let dir = tempfile::tempdir().expect("folder");
        let file = dir.path().join("lib").join("a.rb");
        assert_eq!(tools_for("Ruby", &file), [Tool::Rubocop, Tool::Standardrb]);
        std::fs::write(dir.path().join(".standard.yml"), "").expect("file");
        assert_eq!(tools_for("Ruby", &file), [Tool::Standardrb, Tool::Rubocop]);
    }

    #[test]
    fn a_tool_kept_in_the_project_is_found_before_one_on_the_path() {
        let dir = tempfile::tempdir().expect("folder");
        let bin = dir.path().join("vendor").join("bin");
        std::fs::create_dir_all(&bin).expect("folders");
        let name = if cfg!(windows) {
            "php-cs-fixer.bat"
        } else {
            "php-cs-fixer"
        };
        std::fs::write(bin.join(name), "").expect("file");
        let file = dir.path().join("src").join("a.php");
        let installed = find(Tool::PhpCsFixer, &file, trusted(dir.path())).expect("found");
        assert_eq!(installed.program, bin.join(name));
        assert_eq!(installed.project, dir.path().join("src"));
    }

    #[test]
    fn the_tools_that_run_code_of_the_project_wait_for_trust() {
        let dir = tempfile::tempdir().expect("folder");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("folders");
        let name = if cfg!(windows) {
            "rubocop.bat"
        } else {
            "rubocop"
        };
        std::fs::write(bin.join(name), "").expect("file");
        let file = dir.path().join("a.rb");
        let found = |trusted| {
            let scope = Scope {
                root: dir.path(),
                trusted,
            };
            find_for_language("Ruby", &file, scope).map(|i| i.tool)
        };
        assert_eq!(found(true), Some(Tool::Rubocop));
        // Standard may be on this machine's PATH, but it runs project code as well.
        assert_ne!(found(false), Some(Tool::Rubocop));
        assert!(!Tool::Dart.runs_project_code());
        assert!(!Tool::Ruff.runs_project_code());
        assert!(Tool::PhpCsFixer.runs_project_code());
    }

    #[test]
    fn each_tool_is_asked_for_the_file_it_formats() {
        let path = Path::new("src/a.py");
        let with = |tool: Tool| tool.arguments(path);
        assert_eq!(
            with(Tool::Ruff),
            ["format", "--stdin-filename", "src/a.py", "-"]
        );
        assert_eq!(
            with(Tool::Black),
            ["--quiet", "--stdin-filename", "src/a.py", "-"]
        );
        assert_eq!(with(Tool::Stylua), ["--stdin-filepath", "src/a.py", "-"]);
        assert_eq!(with(Tool::Shfmt), ["--filename", "src/a.py"]);
        assert_eq!(with(Tool::Dart), ["format"]);
        assert_eq!(with(Tool::Mago), ["fmt", "--stdin-input"]);
        assert_eq!(with(Tool::SwiftFormat), ["format"]);
        let rubocop = with(Tool::Rubocop);
        assert_eq!(&rubocop[..2], ["--stdin", "src/a.py"]);
        assert!(rubocop.contains(&"--stderr".to_owned()));
        assert!(rubocop.contains(&"-a".to_owned()));
        assert_eq!(with(Tool::Standardrb), ["--stdin", "src/a.py", "--fix"]);
        assert_eq!(with(Tool::Prettier), ["--stdin-filepath", "src/a.py"]);
    }

    #[test]
    fn rubocop_that_leaves_something_unfixed_still_formats() {
        assert!(Tool::Rubocop.accepts(Some(0)));
        assert!(Tool::Rubocop.accepts(Some(1)));
        assert!(!Tool::Rubocop.accepts(Some(2)));
        assert!(!Tool::Rubocop.accepts(None));
        assert!(Tool::Ruff.accepts(Some(0)));
        assert!(!Tool::Ruff.accepts(Some(1)));
    }

    #[test]
    fn what_ruby_tools_say_before_the_file_is_taken_off() {
        let said = "Inspecting 1 file
C

Offenses:

====================
puts 1
"
        .to_owned();
        assert_eq!(
            Tool::Rubocop.clean(said.clone()),
            "puts 1
"
        );
        assert_eq!(
            Tool::Standardrb.clean(said),
            "puts 1
"
        );
        // What is not preceded by a report is the file.
        assert_eq!(
            Tool::Rubocop.clean(
                "puts 1
"
                .to_owned()
            ),
            "puts 1
"
        );
        let lines = "x = '====================
'
";
        assert_eq!(Tool::Rubocop.clean(lines.to_owned()), lines);
        assert_eq!(
            Tool::Dart.clean(
                "a
====================
b
"
                .to_owned()
            ),
            "a
====================
b
"
        );
    }

    #[test]
    #[ignore = "needs stylua"]
    fn stylua_formats_lua_from_the_standard_input() {
        let dir = tempfile::tempdir().expect("folder");
        let file = dir.path().join("a.lua");
        let installed =
            find(Tool::Stylua, &file, trusted(dir.path())).expect("stylua is installed");
        let text = run(
            &installed,
            &file,
            "local   x=1
print( x )
",
        )
        .expect("formats");
        assert_eq!(
            text,
            "local x = 1
print(x)
"
        );
        let err = run(&installed, &file, "local = =").expect_err("does not parse");
        assert!(err.to_string().starts_with("stylua:"), "{err}");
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
