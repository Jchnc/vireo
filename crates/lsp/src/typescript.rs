//! Which language server a folder gets for TypeScript and JavaScript.
//!
//! TypeScript 7 is the native port of the compiler. Its package has no `tsserver.js`, so
//! `typescript-language-server`, which drives that file, cannot use it, and the language server
//! of TypeScript 7 is the compiler's own executable started with `--lsp --stdio`. A machine may
//! have either kind of TypeScript, and a project its own, so the choice follows what the project
//! uses and falls back to what the machine has.
//!
//! The decision is plain data in, plain data out, like [`crate::safe`]: where things are on the
//! machine the server runs on, and what the project's files say.

use std::path::{Path, PathBuf};

/// The name of the server that drives TypeScript's `tsserver`.
pub const CLASSIC: &str = "typescript-language-server";

/// The name of the server that is the native TypeScript.
pub const NATIVE: &str = "tsgo";

/// The arguments that make the native TypeScript a language server on its standard streams.
pub const NATIVE_ARGS: [&str; 2] = ["--lsp", "--stdio"];

/// The first version of TypeScript that is the native one.
const NATIVE_MAJOR: u64 = 7;

/// How far up from the folder to look for the project's `node_modules`.
const MAX_LEVELS: usize = 24;

/// The server to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// The native TypeScript: the program to run with [`NATIVE_ARGS`].
    Native(PathBuf),
    /// `typescript-language-server`: the program to run.
    Classic(PathBuf),
}

/// Why there is no server to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortfall {
    /// No server for the language is installed.
    NoServer,
    /// `typescript-language-server` is installed, but there is no TypeScript for it to drive:
    /// the project's is the native one, which has no `tsserver.js`, or there is none at all.
    NoTypeScript,
}

/// What a decision looks at.
pub struct Surroundings<'a> {
    /// The folder the server is started for.
    pub root: &'a Path,
    /// Whether the folder is one whose programs may run: the executables a project keeps in its
    /// `node_modules` are its code.
    pub trusted: bool,
    /// What a platform package of TypeScript is called after, such as `win32-x64`; `None` for a
    /// platform the native TypeScript is not built for.
    pub platform: Option<&'a str>,
    /// The text of a file, `None` for a file that is not there.
    pub read: &'a dyn Fn(&Path) -> Option<String>,
    /// Whether a file is there.
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// Where a program of this name is on the `PATH`.
    pub which: &'a dyn Fn(&str) -> Option<PathBuf>,
}

/// What the platform packages of TypeScript are named after on this machine, as Node names it.
#[must_use]
pub fn host_platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "win32-x64",
        ("windows", "aarch64") => "win32-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "arm") => "linux-arm",
        ("macos", "x86_64") => "darwin-x64",
        ("macos", "aarch64") => "darwin-arm64",
        _ => return None,
    })
}

/// The TypeScript of a project, from the nearest `node_modules` that has one.
struct Project {
    /// The `node_modules` folder.
    modules: PathBuf,
    /// The native server in it, when there is one.
    native: Option<PathBuf>,
    /// Whether it has the `tsserver.js` that `typescript-language-server` drives.
    tsserver: bool,
}

/// The server a folder gets, or what is missing for it to get one.
///
/// The project's own TypeScript decides first: the native one runs as its own server, and the
/// classic one is driven by `typescript-language-server`. A project without either, or whose
/// server is not installed, gets what the machine has, the native server first.
///
/// # Errors
/// Fails with what is missing when no server can be started.
pub fn choose(around: &Surroundings<'_>) -> Result<Pick, Shortfall> {
    let project = project_typescript(around);
    if let Some(project) = &project {
        if around.trusted
            && let Some(native) = &project.native
        {
            return Ok(Pick::Native(native.clone()));
        }
        if project.tsserver
            && let Some(server) =
                project_classic(around, project).or_else(|| (around.which)(CLASSIC))
        {
            return Ok(Pick::Classic(server));
        }
    }
    if let Some(native) = machine_native(around) {
        return Ok(Pick::Native(native));
    }
    let classic = (around.which)(CLASSIC);
    match classic {
        Some(server)
            if project.as_ref().is_some_and(|project| project.tsserver)
                || bundled_typescript(&server, around.exists).is_some() =>
        {
            Ok(Pick::Classic(server))
        }
        Some(_) => Err(Shortfall::NoTypeScript),
        None => Err(Shortfall::NoServer),
    }
}

/// The folders of `node_modules` a program installed globally with npm has its packages in,
/// by the layouts of npm on each system: beside the program on Windows, in `lib` of the prefix
/// elsewhere.
#[must_use]
pub fn global_modules(program: &Path) -> Vec<PathBuf> {
    let Some(beside) = program.parent() else {
        return Vec::new();
    };
    let mut folders = vec![beside.join("node_modules")];
    if let Some(prefix) = beside.parent() {
        folders.push(prefix.join("lib").join("node_modules"));
    }
    folders
}

/// The folder `lib` of the `typescript` package that `typescript-language-server`, installed as
/// `server`, comes with: the one it brings, then the one installed next to it. `None` when
/// there is none with a `tsserver.js`.
#[must_use]
pub fn bundled_typescript(server: &Path, exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    global_modules(server).into_iter().find_map(|modules| {
        [
            modules
                .join(CLASSIC)
                .join("node_modules")
                .join("typescript")
                .join("lib"),
            modules.join("typescript").join("lib"),
        ]
        .into_iter()
        .find(|lib| exists(&lib.join("tsserver.js")))
    })
}

/// The nearest `node_modules`, from the folder up, that has a TypeScript. The search goes up as
/// far as the root of the repository the folder is in, where the packages of a monorepo share
/// theirs, and no further: the folders above are not the project's, and another user of the
/// machine may have made one of them.
fn project_typescript(around: &Surroundings<'_>) -> Option<Project> {
    let folders: Vec<&Path> = around.root.ancestors().take(MAX_LEVELS).collect();
    let up_to = folders
        .iter()
        .position(|folder| (around.exists)(&folder.join(".git")))
        .unwrap_or(0);
    folders[..=up_to]
        .iter()
        .map(|folder| folder.join("node_modules"))
        .find_map(|modules| {
            let package = modules.join("typescript");
            let version =
                (around.read)(&package.join("package.json")).and_then(|text| major(&text));
            let native = native_in(&modules, around);
            let tsserver = (around.exists)(&package.join("lib").join("tsserver.js"));
            (version.is_some() || native.is_some() || tsserver).then_some(Project {
                modules,
                native,
                tsserver,
            })
        })
}

/// The executable of the native TypeScript in the `node_modules` folder `modules`: the one of
/// the `typescript` package of version 7 or later, else the one of `@typescript/native-preview`.
/// Each is in a package of its platform, which npm puts beside it, or inside it when the
/// package manager does not hoist optional packages.
fn native_in(modules: &Path, around: &Surroundings<'_>) -> Option<PathBuf> {
    let platform = around.platform?;
    let program = |name: &str| {
        if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        }
    };
    let stable = (around.read)(&modules.join("typescript").join("package.json"))
        .and_then(|text| major(&text))
        .is_some_and(|major| major >= NATIVE_MAJOR);
    let preview = (around.read)(&modules.join("@typescript/native-preview/package.json")).is_some();
    let mut packages = Vec::new();
    if stable {
        packages.push((
            modules.join("typescript"),
            format!("typescript-{platform}"),
            program("tsc"),
        ));
    }
    if preview {
        packages.push((
            modules.join("@typescript/native-preview"),
            format!("native-preview-{platform}"),
            program("tsgo"),
        ));
    }
    packages
        .into_iter()
        .find_map(|(package, platform_package, file)| {
            let relative = Path::new("@typescript")
                .join(platform_package)
                .join("lib")
                .join(file);
            [
                modules.join(&relative),
                package.join("node_modules").join(relative),
            ]
            .into_iter()
            .find(|path| (around.exists)(path))
        })
}

/// `typescript-language-server` of the project, which only a folder that is trusted may run.
fn project_classic(around: &Surroundings<'_>, project: &Project) -> Option<PathBuf> {
    if !around.trusted {
        return None;
    }
    let names: &[&str] = if cfg!(windows) {
        &[
            "typescript-language-server.cmd",
            "typescript-language-server.exe",
        ]
    } else {
        &["typescript-language-server"]
    };
    names
        .iter()
        .map(|name| project.modules.join(".bin").join(name))
        .find(|path| (around.exists)(path))
}

/// The native TypeScript of the machine: the one `@typescript/native-preview` installed as
/// `tsgo`, and the one of a global `typescript` of version 7 or later behind `tsc`.
fn machine_native(around: &Surroundings<'_>) -> Option<PathBuf> {
    let installed_in = |command: &str| {
        let program = (around.which)(command)?;
        let found = global_modules(&program)
            .into_iter()
            .find_map(|modules| native_in(&modules, around));
        Some((program, found))
    };
    if let Some((program, found)) = installed_in(NATIVE) {
        // The shim runs the executable when the packages are not where npm puts them.
        return Some(found.unwrap_or(program));
    }
    installed_in("tsc").and_then(|(_, found)| found)
}

/// The major version in the text of a `package.json`.
fn major(package: &str) -> Option<u64> {
    let value: serde_json::Value = serde_json::from_str(package).ok()?;
    let version = value.get("version")?.as_str()?;
    version.split('.').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    /// A machine and a project, as the files and programs they have.
    #[derive(Default)]
    struct World {
        files: HashMap<String, String>,
        programs: HashMap<String, String>,
        trusted: bool,
    }

    const PLATFORM: &str = "win32-x64";
    const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

    impl World {
        fn trusted() -> Self {
            Self {
                trusted: true,
                ..Self::default()
            }
        }

        fn file(mut self, path: &str, text: &str) -> Self {
            self.files.insert(path.to_owned(), text.to_owned());
            self
        }

        fn program(mut self, name: &str, path: &str) -> Self {
            self.programs.insert(name.to_owned(), path.to_owned());
            self
        }

        /// A project, in the repository `/p`, whose `node_modules` has TypeScript `version` with
        /// its platform package.
        fn project_typescript(self, version: &str) -> Self {
            let package = format!(r#"{{ "name": "typescript", "version": "{version}" }}"#);
            let world = self
                .file("/p/.git", "")
                .file("/p/node_modules/typescript/package.json", &package);
            if version.starts_with("7.") {
                world.file(
                    &format!("/p/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}"),
                    "",
                )
            } else {
                world.file("/p/node_modules/typescript/lib/tsserver.js", "")
            }
        }

        fn choose(&self) -> Result<Pick, Shortfall> {
            let read = |path: &Path| self.files.get(&slashed(path)).cloned();
            let exists = |path: &Path| self.files.contains_key(&slashed(path));
            let which = |name: &str| self.programs.get(name).map(PathBuf::from);
            choose(&Surroundings {
                root: Path::new("/p/app"),
                trusted: self.trusted,
                platform: Some(PLATFORM),
                read: &read,
                exists: &exists,
                which: &which,
            })
        }
    }

    fn slashed(path: &Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }

    macro_rules! native {
        ($path:expr) => {
            Ok(Pick::Native(PathBuf::from($path)))
        };
    }

    macro_rules! classic {
        ($path:expr) => {
            Ok(Pick::Classic(PathBuf::from($path)))
        };
    }

    fn picked(world: &World) -> Result<Pick, Shortfall> {
        match world.choose() {
            Ok(Pick::Native(path)) => Ok(Pick::Native(PathBuf::from(slashed(&path)))),
            Ok(Pick::Classic(path)) => Ok(Pick::Classic(PathBuf::from(slashed(&path)))),
            other => other,
        }
    }

    fn tsc() -> String {
        format!("/p/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}")
    }

    #[test]
    fn a_project_of_typescript_seven_gets_its_own_native_server() {
        let world = World::trusted()
            .project_typescript("7.0.2")
            .program(CLASSIC, "/bin/tsls")
            .program("tsgo", "/bin/tsgo");
        assert_eq!(picked(&world), native!(&tsc()));
    }

    #[test]
    fn a_project_of_typescript_five_keeps_the_server_that_drives_tsserver() {
        let world = World::trusted()
            .project_typescript("5.9.3")
            .program(CLASSIC, "/bin/tsls")
            .program("tsgo", "/bin/tsgo");
        assert_eq!(picked(&world), classic!("/bin/tsls"));
    }

    #[test]
    fn the_server_a_project_installed_for_itself_is_the_one_a_trusted_folder_runs() {
        let bin = if cfg!(windows) {
            "typescript-language-server.cmd"
        } else {
            "typescript-language-server"
        };
        let local = format!("/p/node_modules/.bin/{bin}");
        let world = World::trusted()
            .project_typescript("5.9.3")
            .file(&local, "")
            .program(CLASSIC, "/bin/tsls");
        assert_eq!(picked(&world), classic!(&local));
        let restricted = World {
            trusted: false,
            ..world
        };
        assert_eq!(picked(&restricted), classic!("/bin/tsls"));
    }

    #[test]
    fn the_node_modules_above_the_repository_of_the_folder_are_not_the_projects() {
        let package = r#"{ "name": "typescript", "version": "7.0.2" }"#;
        let world = World::trusted()
            .file("/p/node_modules/typescript/package.json", package)
            .file(&tsc(), "")
            .program("tsgo", "/g/tsgo");
        // No repository holds the folder, so the ones of `/p` are another's.
        assert_eq!(picked(&world), native!("/g/tsgo"));
        let own = world.file("/p/app/node_modules/typescript/package.json", package);
        let own_tsc = format!("/p/app/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}");
        assert_eq!(picked(&own.file(&own_tsc, "")), native!(&own_tsc));
    }
    #[test]
    fn a_folder_that_is_not_trusted_never_runs_the_executable_of_its_project() {
        let world = World::default()
            .project_typescript("7.0.2")
            .program(CLASSIC, "/bin/tsls")
            .file("/bin/node_modules/typescript/lib/tsserver.js", "");
        // The server of the machine, with the TypeScript it brings, is the safe one.
        assert_eq!(picked(&world), classic!("/bin/tsls"));
        let bare = World::default().project_typescript("7.0.2");
        assert_eq!(picked(&bare), Err(Shortfall::NoServer));
        let with_global = bare.program("tsgo", "/g/tsgo");
        assert_eq!(picked(&with_global), native!("/g/tsgo"));
    }

    #[test]
    fn typescript_hoisted_to_a_folder_above_is_the_project_s() {
        let world = World::trusted()
            .file("/.git", "")
            .file(
                "/node_modules/typescript/package.json",
                r#"{ "version": "7.1.0-beta" }"#,
            )
            .file(
                &format!("/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}"),
                "",
            );
        assert_eq!(
            picked(&world),
            native!(&format!(
                "/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}"
            ))
        );
    }

    #[test]
    fn the_native_preview_of_a_project_is_its_native_server_too() {
        let tsgo = format!("/p/node_modules/@typescript/native-preview-{PLATFORM}/lib/tsgo{EXE}");
        let world = World::trusted()
            .file("/p/.git", "")
            .file(
                "/p/node_modules/@typescript/native-preview/package.json",
                r#"{ "version": "7.0.0-dev.20260707.2" }"#,
            )
            .file(&tsgo, "");
        assert_eq!(picked(&world), native!(&tsgo));
        let nested = format!(
            "/p/node_modules/@typescript/native-preview/node_modules/@typescript/native-preview-{PLATFORM}/lib/tsgo{EXE}"
        );
        let nested_world = World::trusted()
            .file("/p/.git", "")
            .file(
                "/p/node_modules/@typescript/native-preview/package.json",
                r#"{ "version": "7.0.0-dev.20260707.2" }"#,
            )
            .file(&nested, "");
        assert_eq!(picked(&nested_world), native!(&nested));
    }

    #[test]
    fn a_project_without_typescript_gets_the_native_server_of_the_machine_first() {
        let world = World::trusted()
            .program("tsgo", "/g/bin/tsgo")
            .program(CLASSIC, "/g/bin/tsls");
        assert_eq!(picked(&world), native!("/g/bin/tsgo"));
    }

    #[test]
    fn a_global_typescript_seven_behind_tsc_is_a_native_server() {
        let world = World::trusted()
            .program("tsc", "/g/bin/tsc")
            .file(
                "/g/bin/node_modules/typescript/package.json",
                r#"{ "version": "7.0.2" }"#,
            )
            .file(
                &format!("/g/bin/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}"),
                "",
            );
        assert_eq!(
            picked(&world),
            native!(&format!(
                "/g/bin/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}"
            ))
        );
        // The prefix of npm elsewhere keeps its packages in `lib`.
        let unix = World::trusted()
            .program("tsc", "/g/bin/tsc")
            .file(
                "/g/lib/node_modules/typescript/package.json",
                r#"{ "version": "7.0.2" }"#,
            )
            .file(
                &format!("/g/lib/node_modules/@typescript/typescript-{PLATFORM}/lib/tsc{EXE}"),
                "",
            );
        assert!(matches!(picked(&unix), Ok(Pick::Native(_))));
    }

    #[test]
    fn a_global_typescript_five_behind_tsc_is_not() {
        let world = World::trusted().program("tsc", "/g/bin/tsc").file(
            "/g/bin/node_modules/typescript/package.json",
            r#"{ "version": "5.9.3" }"#,
        );
        assert_eq!(picked(&world), Err(Shortfall::NoServer));
    }

    #[test]
    fn the_server_that_drives_tsserver_needs_a_typescript_to_drive() {
        let world = World::trusted().program(CLASSIC, "/g/bin/tsls");
        assert_eq!(picked(&world), Err(Shortfall::NoTypeScript));
        let with_typescript = world.file("/g/bin/node_modules/typescript/lib/tsserver.js", "");
        assert_eq!(picked(&with_typescript), classic!("/g/bin/tsls"));
    }

    #[test]
    fn typescript_seven_beside_the_server_is_not_one_to_drive() {
        let world = World::trusted().program(CLASSIC, "/g/bin/tsls").file(
            "/g/bin/node_modules/typescript/package.json",
            r#"{ "version": "7.0.2" }"#,
        );
        assert_eq!(picked(&world), Err(Shortfall::NoTypeScript));
    }

    #[test]
    fn the_typescript_the_server_brings_is_found_in_every_layout_of_npm() {
        let exists = |wanted: &'static str| {
            let files: HashSet<&str> = HashSet::from([wanted]);
            move |path: &Path| files.contains(slashed(path).as_str())
        };
        let own = "/g/bin/node_modules/typescript-language-server/node_modules/typescript/lib";
        let server = Path::new("/g/bin/tsls");
        let found = bundled_typescript(
            server,
            &exists(
                "/g/bin/node_modules/typescript-language-server/node_modules/typescript/lib/tsserver.js",
            ),
        );
        assert_eq!(found.map(|lib| slashed(&lib)), Some(own.to_owned()));
        let sibling = bundled_typescript(
            server,
            &exists("/g/lib/node_modules/typescript/lib/tsserver.js"),
        );
        assert_eq!(
            sibling.map(|lib| slashed(&lib)),
            Some("/g/lib/node_modules/typescript/lib".to_owned())
        );
        assert_eq!(bundled_typescript(server, &exists("/elsewhere")), None);
    }

    #[test]
    fn nothing_installed_is_no_server() {
        assert_eq!(picked(&World::trusted()), Err(Shortfall::NoServer));
    }

    #[test]
    fn a_platform_without_a_native_build_has_no_native_server() {
        let world = World::trusted().project_typescript("7.0.2");
        let read = |path: &Path| world.files.get(&slashed(path)).cloned();
        let exists = |path: &Path| world.files.contains_key(&slashed(path));
        let which = |_: &str| None;
        let around = Surroundings {
            root: Path::new("/p/app"),
            trusted: true,
            platform: None,
            read: &read,
            exists: &exists,
            which: &which,
        };
        assert_eq!(choose(&around), Err(Shortfall::NoServer));
    }

    #[test]
    fn the_major_version_is_read_from_a_package_file() {
        assert_eq!(major(r#"{ "version": "7.0.2" }"#), Some(7));
        assert_eq!(major(r#"{ "version": "7.1.0-beta" }"#), Some(7));
        assert_eq!(major(r#"{ "version": "5.9.3" }"#), Some(5));
        assert_eq!(major(r#"{ "version": "x" }"#), None);
        assert_eq!(major("not json"), None);
    }

    #[test]
    fn the_host_is_a_platform_the_packages_are_named_after_or_none() {
        if let Some(platform) = host_platform() {
            assert!(platform.contains('-'), "{platform}");
        }
    }
}
