//! The tools that build Java and Kotlin: Maven and Gradle, found by their build files, and
//! the compilers for a project that has none.

use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::jdk::{Jdk, exe};
use crate::sources::package_of_text;

/// What builds a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    /// Maven, which a `pom.xml` configures.
    Maven,
    /// Gradle, which a `build.gradle` or `build.gradle.kts` configures.
    Gradle,
}

impl Tool {
    /// The name people know it by.
    pub fn label(self) -> &'static str {
        match self {
            Self::Maven => "Maven",
            Self::Gradle => "Gradle",
        }
    }

    /// The files that tell a folder is a project of this tool's.
    pub fn build_files(self) -> &'static [&'static str] {
        match self {
            Self::Maven => &["pom.xml"],
            Self::Gradle => &[
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
                "settings.gradle.kts",
            ],
        }
    }

    /// The tool of a folder whose files `has` tells of: Gradle first, as a project that has
    /// both is built with it.
    pub fn in_files(has: impl Fn(&str) -> bool) -> Option<Self> {
        [Self::Gradle, Self::Maven]
            .into_iter()
            .find(|tool| tool.build_files().iter().any(|name| has(name)))
    }

    /// The program that builds the project in `dir`: the wrapper the project ships, else the
    /// tool on the `PATH`; `None` when there is neither.
    pub fn program(self, dir: &Path) -> Option<PathBuf> {
        let (wrapper, tool) = match (self, cfg!(windows)) {
            (Self::Gradle, true) => ("gradlew.bat", "gradle"),
            (Self::Gradle, false) => ("gradlew", "gradle"),
            (Self::Maven, true) => ("mvnw.cmd", "mvn"),
            (Self::Maven, false) => ("mvnw", "mvn"),
        };
        let shipped = dir.join(wrapper);
        if shipped.is_file() {
            return Some(shipped);
        }
        which::which(tool).ok()
    }

    /// How to get the tool, for the message that says it is missing.
    pub fn install_hint(self) -> &'static str {
        match self {
            Self::Maven => {
                "Install Maven (maven.apache.org) and put `mvn` on the PATH, or add the Maven wrapper to the project with `mvn wrapper:wrapper`."
            }
            Self::Gradle => {
                "Install Gradle (gradle.org) and put `gradle` on the PATH, or add the Gradle wrapper to the project with `gradle wrapper`."
            }
        }
    }

    /// The page that has the tool's downloads.
    pub fn download_page(self) -> &'static str {
        match self {
            Self::Maven => "https://maven.apache.org/download.cgi",
            Self::Gradle => "https://gradle.org/install/",
        }
    }
}

/// A project of Maven or Gradle: where its build file is, and what builds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// The folder of the build file, which the tool runs in.
    pub dir: PathBuf,
    /// The tool.
    pub tool: Tool,
    /// The folder of the Maven project that builds this module together with its siblings, which
    /// a module that depends on one of them has to be built from; `None` for a module that stands
    /// alone and for Gradle, whose projects find each other themselves.
    pub reactor: Option<PathBuf>,
    /// The `artifactId` of a Maven module that is built with its siblings, which selects it
    /// whatever way its folder is spelled.
    pub artifact: Option<String>,
}

impl Module {
    /// A module that the tool builds on its own.
    pub fn alone(dir: PathBuf, tool: Tool) -> Self {
        Self {
            dir,
            tool,
            reactor: None,
            artifact: None,
        }
    }

    /// The folder the tool runs in to build the module, and the arguments that select it there:
    /// the module's own for a project that stands alone, else the top of the project it is part
    /// of, asked for with the modules it depends on (`-pl <module> -am`). The module is named by
    /// its artifact, which Maven finds by what the poms say; a folder is matched against the
    /// path the project was opened by, which fails when that is spelled another way, as the
    /// short names of Windows are.
    pub fn build_place(&self) -> (PathBuf, Vec<String>) {
        let Some(top) = &self.reactor else {
            return (self.dir.clone(), Vec::new());
        };
        let inside = self
            .dir
            .strip_prefix(top)
            .map(|inside| {
                inside
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .unwrap_or_default();
        let mut args = Vec::new();
        if !inside.is_empty() {
            let selected = self
                .artifact
                .as_ref()
                .map_or(inside, |artifact| format!(":{artifact}"));
            args.extend(["-pl".to_owned(), selected, "-am".to_owned()]);
        }
        (top.clone(), args)
    }
}

/// The `artifactId` that a `pom.xml` gives its project: the project's own, not its parent's, a
/// dependency's or a plugin's. `None` when the text is no pom, or the id is a property that is
/// not spelled out.
pub fn maven_artifact(pom: &str) -> Option<String> {
    let document = roxmltree::Document::parse(pom).ok()?;
    let id = document
        .root_element()
        .children()
        .find(|child| child.has_tag_name("artifactId"))?
        .text()?
        .trim()
        .to_owned();
    (!id.is_empty() && !id.contains("${")).then_some(id)
}

/// The module of the closest build file around `file`, looked for upwards as far as `root`.
pub fn find_module(file: &Path, root: &Path) -> Option<Module> {
    let mut dir = file.parent();
    while let Some(current) = dir {
        if let Some(tool) = Tool::in_files(|name| current.join(name).is_file()) {
            let read = |pom: &Path| std::fs::read_to_string(pom).ok();
            let reactor = (tool == Tool::Maven)
                .then(|| maven_reactor(current, root, &read))
                .flatten();
            let artifact = reactor
                .as_ref()
                .and_then(|_| maven_artifact(&read(&current.join("pom.xml"))?));
            return Some(Module {
                dir: current.to_path_buf(),
                tool,
                reactor,
                artifact,
            });
        }
        if current == root || current.parent().is_none() {
            return None;
        }
        dir = current.parent();
    }
    None
}

static MODULE_ELEMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<module>\s*([^<]*?)\s*</module>").expect("a pattern"));

static XML_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("a pattern"));

/// The folders a `pom.xml` lists as its modules, relative to the pom's folder.
fn modules_of_pom(pom: &str) -> Vec<String> {
    let text = XML_COMMENT.replace_all(pom, "");
    MODULE_ELEMENT
        .captures_iter(&text)
        .map(|found| {
            let entry = found[1].replace('\\', "/");
            // A module may name its pom file instead of its folder.
            entry
                .strip_suffix("/pom.xml")
                .map_or(entry.clone(), str::to_owned)
        })
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// `base` joined with `entry`, with its `.` and `..` folded away.
fn joined(base: &Path, entry: &str) -> PathBuf {
    let mut out = base.to_path_buf();
    for part in Path::new(entry).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => out.push(name),
            _ => {}
        }
    }
    out
}

/// Whether the project in `dir` lists `target` as a module, or lists a module that lists it.
fn lists_module(
    dir: &Path,
    target: &Path,
    read: &dyn Fn(&Path) -> Option<String>,
    depth: usize,
) -> bool {
    let Some(pom) = read(&dir.join("pom.xml")) else {
        return false;
    };
    modules_of_pom(&pom).iter().any(|entry| {
        let module = joined(dir, entry);
        module == target
            || (depth > 0
                && target.starts_with(&module)
                && lists_module(&module, target, read, depth - 1))
    })
}

/// The folder of the topmost Maven project around `module`, as far up as `root`, that builds it as
/// one of its modules; `read` gives the text of a file. Such a module is built from there, since
/// the modules it depends on are not anywhere else.
pub fn maven_reactor(
    module: &Path,
    root: &Path,
    read: &dyn Fn(&Path) -> Option<String>,
) -> Option<PathBuf> {
    let mut tops: Vec<&Path> = module
        .ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .collect();
    tops.reverse();
    tops.into_iter()
        .find(|top| lists_module(top, module, read, 8))
        .map(Path::to_path_buf)
}

/// The folder a source file's package starts at: `src/app/Main.java` of package `app` is in
/// the source root `src`.
pub fn source_root(file: &Path, text: &str) -> PathBuf {
    let package = package_of_text(text);
    let mut dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    for part in package.split('.').rev().filter(|part| !part.is_empty()) {
        if dir.file_name().is_some_and(|name| name == part) {
            dir.pop();
        } else {
            // The folders do not follow the package, as Kotlin allows: the file's own.
            return file.parent().map(Path::to_path_buf).unwrap_or_default();
        }
    }
    dir
}

/// Whether a source file is Kotlin.
pub fn is_kotlin(file: &Path) -> bool {
    file.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("kt") || ext.eq_ignore_ascii_case("kts"))
}

/// A command that builds, as a program and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The program.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The folder it runs in.
    pub cwd: PathBuf,
    /// The classes it makes go here, when it is a compiler.
    pub output: Option<PathBuf>,
}

/// The compile of a Java file that has no build file: `javac` with debug information, into
/// `out`, with the other sources of its package folders found by `source_root`, and the jars
/// of the project's `lib` folder when it has one.
pub fn javac(
    jdk: &Jdk,
    file: &Path,
    source_root: &Path,
    out: &Path,
    libs: &[PathBuf],
) -> Option<Command> {
    let program = jdk.javac()?;
    let mut args = vec![
        "-g".to_owned(),
        "-encoding".to_owned(),
        "UTF-8".to_owned(),
        "-d".to_owned(),
        out.display().to_string(),
        "-sourcepath".to_owned(),
        source_root.display().to_string(),
    ];
    if !libs.is_empty() {
        args.push("-cp".to_owned());
        args.push(join_paths(libs));
    }
    args.push(file.display().to_string());
    Some(Command {
        program,
        args,
        cwd: source_root.to_path_buf(),
        output: Some(out.to_path_buf()),
    })
}

/// The compile of the Java sources of a project that has Kotlin too, after the Kotlin is
/// compiled: `javac` is given the sources listed in `argument_file` (see [`argument_file`]),
/// with the classes of the Kotlin and the libraries on its class path, and puts its classes
/// beside those. Kotlin sees the Java sources by itself, and Java needs the Kotlin classes, so
/// the two go in that order.
pub fn javac_sources(
    jdk: &Jdk,
    argument_file: &Path,
    source_root: &Path,
    out: &Path,
    class_path: &[PathBuf],
) -> Option<Command> {
    let program = jdk.javac()?;
    let args = vec![
        "-g".to_owned(),
        "-encoding".to_owned(),
        "UTF-8".to_owned(),
        "-d".to_owned(),
        out.display().to_string(),
        "-cp".to_owned(),
        join_paths(class_path),
        format!("@{}", argument_file.display()),
    ];
    Some(Command {
        program,
        args,
        cwd: source_root.to_path_buf(),
        output: Some(out.to_path_buf()),
    })
}

/// The text of the argument file that names `sources` to `javac`, which a long list does not
/// fit on the command line as: one quoted path to a line, with forward slashes, for a
/// backslash is an escape there.
pub fn argument_file(sources: &[PathBuf]) -> String {
    sources.iter().fold(String::new(), |mut text, path| {
        let _ = writeln!(
            text,
            "\"{}\"",
            path.display().to_string().replace('\\', "/")
        );
        text
    })
}

/// The Kotlin compiler and what comes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kotlin {
    /// `kotlinc`.
    pub compiler: PathBuf,
    /// The folder that has its `bin` and `lib`.
    pub home: PathBuf,
}

impl Kotlin {
    /// The libraries every Kotlin program needs: its standard library.
    pub fn libraries(&self) -> Vec<PathBuf> {
        [
            "kotlin-stdlib.jar",
            "kotlin-stdlib-jdk8.jar",
            "kotlin-stdlib-jdk7.jar",
        ]
        .iter()
        .map(|name| self.home.join("lib").join(name))
        .filter(|path| path.is_file())
        .collect()
    }
}

/// The Kotlin compiler: `KOTLIN_HOME`, else the `kotlinc` on the `PATH`, else where it is
/// usually installed.
pub fn find_kotlin() -> Option<Kotlin> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let script = if cfg!(windows) {
        "kotlinc.bat"
    } else {
        "kotlinc"
    };
    let mut homes: Vec<PathBuf> = var("KOTLIN_HOME").into_iter().collect();
    if let Ok(found) = which::which("kotlinc") {
        // `bin/kotlinc` of a folder that has `lib` too.
        if let Some(home) = found.parent().and_then(Path::parent) {
            homes.push(home.to_path_buf());
        }
    }
    let user = var("USERPROFILE").or_else(|| var("HOME"));
    homes.extend(user.iter().flat_map(|home| {
        [
            home.join(".sdkman/candidates/kotlin/current"),
            home.join("kotlinc"),
        ]
    }));
    homes.extend(var("LOCALAPPDATA").map(|dir| dir.join("Programs").join("kotlinc")));
    homes.extend(var("ProgramFiles").map(|dir| dir.join("kotlinc")));
    homes.extend(["/usr/local/kotlinc", "/opt/kotlinc", "/usr/share/kotlin"].map(PathBuf::from));
    homes.into_iter().find_map(|home| {
        let compiler = home.join("bin").join(script);
        let compiler = if compiler.is_file() {
            compiler
        } else {
            let plain = home.join("bin").join(exe("kotlinc"));
            plain.is_file().then_some(plain)?
        };
        Some(Kotlin { compiler, home })
    })
}

/// The compile of Kotlin sources that have no build file: everything in `source_root` into
/// `out`, with the project's jars.
pub fn kotlinc(kotlin: &Kotlin, source_root: &Path, out: &Path, libs: &[PathBuf]) -> Command {
    let mut args = vec![
        source_root.display().to_string(),
        "-d".to_owned(),
        out.display().to_string(),
    ];
    if !libs.is_empty() {
        args.push("-cp".to_owned());
        args.push(join_paths(libs));
    }
    Command {
        program: kotlin.compiler.clone(),
        args,
        cwd: source_root.to_path_buf(),
        output: Some(out.to_path_buf()),
    }
}

/// Paths joined the way a class path is.
pub fn join_paths(paths: &[PathBuf]) -> String {
    let separator = if cfg!(windows) { ";" } else { ":" };
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(separator)
}

/// The jars of the `lib` folders of a project, which a project with no build file keeps its
/// libraries in.
pub fn jars_of(root: &Path) -> Vec<PathBuf> {
    ["lib", "libs"]
        .iter()
        .filter_map(|name| std::fs::read_dir(root.join(name)).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_built_by_the_tool_whose_files_it_has() {
        assert_eq!(Tool::in_files(|name| name == "pom.xml"), Some(Tool::Maven));
        assert_eq!(
            Tool::in_files(|name| name == "build.gradle.kts"),
            Some(Tool::Gradle)
        );
        assert_eq!(
            Tool::in_files(|name| name == "pom.xml" || name == "settings.gradle"),
            Some(Tool::Gradle)
        );
        assert_eq!(Tool::in_files(|_| false), None);
    }

    #[test]
    fn the_wrapper_of_a_project_comes_before_the_tool_on_the_path() {
        let folder = tempfile::tempdir().expect("folder");
        let wrapper = if cfg!(windows) { "mvnw.cmd" } else { "mvnw" };
        std::fs::write(folder.path().join(wrapper), "").expect("a wrapper");
        assert_eq!(
            Tool::Maven.program(folder.path()),
            Some(folder.path().join(wrapper))
        );
    }

    #[test]
    fn the_module_is_the_closest_build_file_around_the_file() {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path();
        let module = root.join("app");
        let file = module.join("src/main/java/demo/App.java");
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("folders");
        std::fs::write(root.join("pom.xml"), "").expect("root pom");
        std::fs::write(module.join("build.gradle"), "").expect("module build");
        assert_eq!(
            find_module(&file, root),
            Some(Module::alone(module, Tool::Gradle))
        );
        let loose = root.join("tools/Loose.java");
        std::fs::create_dir_all(loose.parent().expect("a parent")).expect("folders");
        assert_eq!(
            find_module(&loose, root).map(|module| module.tool),
            Some(Tool::Maven)
        );
        assert_eq!(find_module(&loose, &root.join("tools")), None);
    }

    /// The poms of a project, found by the folder they are in.
    fn reactor_of(poms: &[(&str, &str)], module: &str) -> Option<PathBuf> {
        let read = |path: &Path| {
            poms.iter()
                .find(|(dir, _)| Path::new(dir).join("pom.xml") == path)
                .map(|(_, text)| (*text).to_owned())
        };
        maven_reactor(Path::new(module), Path::new("/p"), &read)
    }

    #[test]
    fn a_maven_module_is_built_from_the_topmost_project_that_lists_it() {
        let parent = "<modules><!-- <module>old</module> --><module>core</module>
<module> services/api </module></modules>";
        let services = "<modules><module>api</module></modules>";
        let poms = [
            ("/p", parent),
            ("/p/core", ""),
            ("/p/services", services),
            ("/p/services/api", ""),
        ];
        assert_eq!(reactor_of(&poms, "/p/core"), Some(PathBuf::from("/p")));
        assert_eq!(
            reactor_of(&poms, "/p/services/api"),
            Some(PathBuf::from("/p"))
        );
        // A project that nobody lists, and one that is commented out, stand alone.
        assert_eq!(reactor_of(&poms, "/p/old"), None);
        assert_eq!(reactor_of(&poms, "/p/other"), None);
        // The folder of the top project is not its own module.
        assert_eq!(reactor_of(&poms, "/p"), None);
    }

    #[test]
    fn the_artifact_is_the_projects_own_and_not_its_parents_or_dependencies() {
        let pom = "<project><parent><groupId>g</groupId><artifactId>parent</artifactId></parent>
<!-- <artifactId>old</artifactId> -->
<artifactId> app-core </artifactId>
<dependencies><dependency><artifactId>guava</artifactId></dependency></dependencies></project>";
        assert_eq!(maven_artifact(pom), Some("app-core".to_owned()));
        // A pom that declares its namespace, as they all do.
        assert_eq!(
            maven_artifact(
                "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><artifactId>app</artifactId></project>"
            ),
            Some("app".to_owned())
        );
        assert_eq!(maven_artifact("<project/>"), None);
        assert_eq!(maven_artifact("not xml"), None);
        assert_eq!(
            maven_artifact("<project><artifactId>${name}</artifactId></project>"),
            None
        );
    }

    #[test]
    fn a_module_found_in_a_project_knows_its_artifact() {
        let folder = tempfile::tempdir().expect("folder");
        let root = folder.path();
        std::fs::create_dir_all(root.join("app/src")).expect("folders");
        std::fs::write(
            root.join("pom.xml"),
            "<project><modules><module>app</module></modules></project>",
        )
        .expect("root pom");
        std::fs::write(
            root.join("app/pom.xml"),
            "<project><artifactId>demo-app</artifactId></project>",
        )
        .expect("module pom");
        let module = find_module(&root.join("app/src/App.java"), root).expect("a module");
        assert_eq!(module.artifact.as_deref(), Some("demo-app"));
        assert_eq!(module.build_place().1, ["-pl", ":demo-app", "-am"]);
    }

    #[test]
    fn modules_are_listed_by_folder_even_when_they_name_a_pom_or_a_sibling() {
        let pom = "<modules><module>a/pom.xml</module><module>../shared</module></modules>";
        assert_eq!(modules_of_pom(pom), ["a", "../shared"]);
        assert_eq!(
            joined(Path::new("/p/app"), "../shared"),
            PathBuf::from("/p/shared")
        );
    }

    #[test]
    fn a_module_of_a_project_is_selected_with_the_modules_it_needs() {
        let alone = Module::alone(PathBuf::from("/p/app"), Tool::Maven);
        assert_eq!(alone.build_place(), (PathBuf::from("/p/app"), Vec::new()));
        let part = Module {
            dir: PathBuf::from("/p/services/api"),
            tool: Tool::Maven,
            reactor: Some(PathBuf::from("/p")),
            artifact: None,
        };
        assert_eq!(
            part.build_place(),
            (
                PathBuf::from("/p"),
                ["-pl", "services/api", "-am"].map(str::to_owned).to_vec()
            )
        );
        // With its artifact the module is found by what the poms say, not by how its folder is
        // spelled.
        let named = Module {
            artifact: Some("api".to_owned()),
            ..part
        };
        assert_eq!(
            named.build_place().1,
            ["-pl", ":api", "-am"].map(str::to_owned).to_vec()
        );
        let top = Module {
            dir: PathBuf::from("/p"),
            tool: Tool::Maven,
            reactor: Some(PathBuf::from("/p")),
            artifact: None,
        };
        assert_eq!(top.build_place(), (PathBuf::from("/p"), Vec::new()));
    }

    #[test]
    fn the_source_root_is_where_the_package_begins() {
        let file = Path::new("/p/src/app/util/Tool.java");
        assert_eq!(
            source_root(file, "package app.util;\nclass Tool {}"),
            PathBuf::from("/p/src")
        );
        assert_eq!(
            source_root(file, "class Tool {}"),
            PathBuf::from("/p/src/app/util")
        );
        // A package that the folders do not follow leaves the file's folder.
        assert_eq!(
            source_root(file, "package other;"),
            PathBuf::from("/p/src/app/util")
        );
    }

    #[test]
    fn javac_is_told_to_keep_the_names_of_variables() {
        let folder = tempfile::tempdir().expect("folder");
        let home = folder.path().join("jdk");
        std::fs::create_dir_all(home.join("bin")).expect("bin");
        std::fs::write(home.join("bin").join(exe("java")), "").expect("java");
        std::fs::write(home.join("bin").join(exe("javac")), "").expect("javac");
        let jdk = Jdk::at(&home).expect("a jdk");
        let command = javac(
            &jdk,
            Path::new("/p/src/Main.java"),
            Path::new("/p/src"),
            Path::new("/c/out"),
            &[PathBuf::from("/p/lib/a.jar")],
        )
        .expect("a command");
        assert_eq!(command.args[0], "-g");
        assert!(command.args.windows(2).any(|pair| pair == ["-d", "/c/out"]));
        assert!(
            command
                .args
                .windows(2)
                .any(|pair| pair[0] == "-cp" && pair[1].ends_with("a.jar"))
        );
        assert_eq!(
            command.args.last().map(String::as_str),
            Some("/p/src/Main.java")
        );
        assert!(
            javac(
                &Jdk {
                    home: folder.path().to_path_buf(),
                    major: None
                },
                Path::new("x"),
                Path::new("."),
                Path::new("o"),
                &[]
            )
            .is_none()
        );
    }

    #[test]
    fn kotlin_is_found_by_its_home_and_brings_its_library() {
        let folder = tempfile::tempdir().expect("folder");
        let home = folder.path().join("kotlinc");
        std::fs::create_dir_all(home.join("lib")).expect("lib");
        std::fs::write(home.join("lib/kotlin-stdlib.jar"), "").expect("stdlib");
        let kotlin = Kotlin {
            compiler: home.join("bin/kotlinc"),
            home: home.clone(),
        };
        assert_eq!(kotlin.libraries(), [home.join("lib/kotlin-stdlib.jar")]);
        let command = kotlinc(
            &kotlin,
            Path::new("/p/src"),
            Path::new("/c/out"),
            &kotlin.libraries(),
        );
        assert_eq!(command.args[..3], ["/p/src", "-d", "/c/out"]);
        assert_eq!(command.args[3], "-cp");
    }

    #[test]
    fn kotlin_files_are_told_by_their_extension() {
        assert!(is_kotlin(Path::new("a/Main.kt")));
        assert!(is_kotlin(Path::new("build.gradle.kts")));
        assert!(!is_kotlin(Path::new("Main.java")));
    }
}
