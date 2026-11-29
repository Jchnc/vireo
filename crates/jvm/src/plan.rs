//! What it takes to run a program of Java or Kotlin, in the two steps that the editor
//! has a build between: [`prepare`] finds the JDK and the tools and says what to build, and
//! [`Plan::finish`] asks the build tool for the libraries once it is built, and says what to run.

use std::collections::VecDeque;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::build::{self, Command, Kotlin, Module, Tool};
use crate::classpath;
use crate::jdk::{self, Jdk, Places};
use crate::{mains, sources};

/// What is asked: the program of a source file.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    /// The source file whose program runs.
    pub file: &'a Path,
    /// The folder of the project that is open.
    pub root: &'a Path,
    /// The class to run, when it is not the file's.
    pub class: Option<&'a str>,
    /// The JDK to use, when the configuration names one.
    pub java_home: Option<&'a Path>,
    /// A folder to keep what is learned and what is built.
    pub cache: &'a Path,
}

/// Why a program cannot be run, which people can mend: what is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// There is no Java on this machine.
    NoJdk,
    /// There is a Java, but it has no compiler: a JRE.
    NoCompiler(PathBuf),
    /// The project is built by a tool that is not installed.
    NoTool(Tool),
    /// The file is Kotlin and there is no Kotlin compiler for it.
    NoKotlin,
    /// The file has no `main` and no class was named.
    NoMain(PathBuf),
    /// Something else is wrong, in words.
    Other(String),
}

/// What to tell people of a problem, and where to go to mend it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    /// What is missing, as a title.
    pub title: String,
    /// What to do about it.
    pub body: String,
    /// The label of the button that helps, and the page it opens.
    pub fix: Option<(&'static str, &'static str)>,
}

/// The page of the downloads of a JDK.
pub const JDK_DOWNLOADS: &str = "https://adoptium.net/temurin/releases/";
/// The page about the Kotlin compiler.
pub const KOTLIN_DOWNLOADS: &str = "https://kotlinlang.org/docs/command-line.html";

impl Problem {
    /// How to say it to people.
    pub fn advice(&self) -> Advice {
        match self {
            Self::NoJdk => Advice {
                title: "No JDK found".to_owned(),
                body: "Java programs need a JDK. Install one, or set JAVA_HOME to the folder of one, then try again."
                    .to_owned(),
                fix: Some(("Get a JDK", JDK_DOWNLOADS)),
            },
            Self::NoCompiler(home) => Advice {
                title: "This Java cannot compile".to_owned(),
                body: format!(
                    "{} is a JRE, which runs programs but does not compile them. Install a JDK, or set JAVA_HOME to one.",
                    home.display()
                ),
                fix: Some(("Get a JDK", JDK_DOWNLOADS)),
            },
            Self::NoTool(tool) => Advice {
                title: format!("{} not found", tool.label()),
                body: format!("This project is built with {}. {}", tool.label(), tool.install_hint()),
                fix: Some(("Get it", tool.download_page())),
            },
            Self::NoKotlin => Advice {
                title: "No Kotlin compiler found".to_owned(),
                body: "Kotlin files outside a Gradle or Maven project need the Kotlin compiler (kotlinc) on the PATH, or KOTLIN_HOME set to it."
                    .to_owned(),
                fix: Some(("Get Kotlin", KOTLIN_DOWNLOADS)),
            },
            Self::NoMain(file) => Advice {
                title: "Nothing to run".to_owned(),
                body: format!(
                    "{} has no main function. Name the class to run with \"mainClass\" in a launch configuration.",
                    file.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned())
                ),
                fix: None,
            },
            Self::Other(message) => Advice {
                title: "Debugging could not start".to_owned(),
                body: message.clone(),
                fix: None,
            },
        }
    }
}

/// How the libraries will be found once the build is done.
#[derive(Debug, Clone)]
enum Source {
    /// A Maven or Gradle project: the tool says.
    Module { module: Module, program: PathBuf },
    /// A compiler's output and the jars beside the sources.
    Plain { out: PathBuf, libs: Vec<PathBuf> },
}

/// What is to be built and run.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The JDK that builds and runs it.
    pub jdk: Jdk,
    /// The commands that build it, one after the other, each when the one before it has
    /// succeeded: a Kotlin and Java folder is compiled in two, and a program of a build tool in
    /// one.
    pub builds: VecDeque<Command>,
    source: Source,
    class: String,
    root: PathBuf,
    source_root: PathBuf,
    cache: PathBuf,
}

/// What a program needs to be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    /// The class whose `main` runs.
    pub main_class: String,
    /// Where its classes and libraries are.
    pub class_path: Vec<String>,
    /// The folders that hold its sources.
    pub source_paths: Vec<String>,
    /// The folder of the project.
    pub project_root: PathBuf,
    /// The JDK it runs with.
    pub java_home: PathBuf,
}

/// Where the compilers of a project with no build file put their classes.
fn output_folder(cache: &Path, root: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    root.hash(&mut hasher);
    cache
        .join("classes")
        .join(format!("{:016x}", hasher.finish()))
}

/// What can be found, which tests replace.
pub struct Finders<'a> {
    /// The JDK.
    pub jdk: &'a dyn Fn(Option<&Path>) -> Option<Jdk>,
    /// The program of a build tool in a folder.
    pub tool: &'a dyn Fn(Tool, &Path) -> Option<PathBuf>,
    /// The Kotlin compiler.
    pub kotlin: &'a dyn Fn() -> Option<Kotlin>,
}

/// Finds out what to build and run for `request`, with what this machine has.
pub fn prepare(request: &Request<'_>) -> Result<Plan, Problem> {
    prepare_with(
        request,
        &Finders {
            jdk: &|named| jdk::find(named, &Places::system()),
            tool: &|tool, dir| tool.program(dir),
            kotlin: &build::find_kotlin,
        },
    )
}

/// As [`prepare`], with the places things are looked for.
pub fn prepare_with(request: &Request<'_>, finders: &Finders<'_>) -> Result<Plan, Problem> {
    let jdk = (finders.jdk)(request.java_home).ok_or(Problem::NoJdk)?;
    let text = std::fs::read_to_string(request.file)
        .map_err(|error| Problem::Other(format!("{}: {error}", request.file.display())))?;
    let class = match request.class {
        Some(class) => class.to_owned(),
        None => mains::class_of(request.file, &text)
            .ok_or_else(|| Problem::NoMain(request.file.to_path_buf()))?,
    };
    let source_root = build::source_root(request.file, &text);
    let cache = request.cache.to_path_buf();
    let common = |builds: Vec<Command>, source| Plan {
        jdk: jdk.clone(),
        builds: builds.into(),
        source,
        class: class.clone(),
        root: request.root.to_path_buf(),
        source_root: source_root.clone(),
        cache: cache.clone(),
    };
    if let Some(module) = build::find_module(request.file, request.root) {
        let program =
            (finders.tool)(module.tool, &module.dir).ok_or(Problem::NoTool(module.tool))?;
        let (cwd, select) = module.build_place();
        let mut args: Vec<String> = match module.tool {
            Tool::Maven => ["-q", "-B"].map(str::to_owned).to_vec(),
            Tool::Gradle => ["-q", "--console=plain"].map(str::to_owned).to_vec(),
        };
        args.extend(select);
        args.extend(match module.tool {
            Tool::Maven => vec!["test-compile".to_owned()],
            Tool::Gradle => vec!["classes".to_owned(), "testClasses".to_owned()],
        });
        let command = Command {
            program: program.clone(),
            args,
            cwd,
            output: None,
        };
        return Ok(common(vec![command], Source::Module { module, program }));
    }
    let libs = build::jars_of(request.root);
    let out = output_folder(request.cache, request.root);
    let sources = sources::sources_below(&source_root);
    // Kotlin is compiled when the file is, and when the folder has some, if there is a compiler
    // for it: a Java file that needs none is built as before.
    let wants_kotlin =
        build::is_kotlin(request.file) || sources.iter().any(|file| build::is_kotlin(file));
    let kotlin = wants_kotlin.then(finders.kotlin).flatten();
    if build::is_kotlin(request.file) && kotlin.is_none() {
        return Err(Problem::NoKotlin);
    }
    let no_compiler = || Problem::NoCompiler(jdk.home.clone());
    let Some(kotlin) = kotlin else {
        let command =
            build::javac(&jdk, request.file, &source_root, &out, &libs).ok_or_else(no_compiler)?;
        return Ok(common(vec![command], Source::Plain { out, libs }));
    };
    let mut libraries = kotlin.libraries();
    libraries.extend(libs.iter().cloned());
    let mut builds = vec![build::kotlinc(&kotlin, &source_root, &out, &libs)];
    let java: Vec<PathBuf> = sources
        .into_iter()
        .filter(|file| !build::is_kotlin(file))
        .collect();
    if !java.is_empty() {
        // Kotlin reads the Java sources it needs, but compiles none of them: `javac` does that
        // after it, with the Kotlin classes on its class path.
        let argument_file = out.with_extension("javac");
        std::fs::create_dir_all(request.cache.join("classes"))
            .and_then(|()| std::fs::write(&argument_file, build::argument_file(&java)))
            .map_err(|error| Problem::Other(format!("{}: {error}", argument_file.display())))?;
        let class_path: Vec<PathBuf> = std::iter::once(out.clone())
            .chain(libraries.iter().cloned())
            .collect();
        builds.push(
            build::javac_sources(&jdk, &argument_file, &source_root, &out, &class_path)
                .ok_or_else(no_compiler)?,
        );
    }
    let source = Source::Plain {
        out,
        libs: libraries,
    };
    Ok(common(builds, source))
}

impl Plan {
    /// The next command of the build, which is taken off the plan: `None` once the build is
    /// done.
    pub fn next_build(&mut self) -> Option<Command> {
        self.builds.pop_front()
    }

    /// Once the build is done: asks the build tool for the libraries, which may take a while the
    /// first time, and says what to run.
    pub fn finish(&self) -> Result<Ready, String> {
        let (class_path, source_paths) = match &self.source {
            Source::Module { module, program } => {
                let found = classpath::libraries(
                    module,
                    program,
                    &self.jdk,
                    &self.cache.join("libraries"),
                )?;
                (found.class_path, found.source_paths)
            }
            Source::Plain { out, libs, .. } => {
                let mut class_path = vec![out.display().to_string()];
                class_path.extend(libs.iter().map(|path| path.display().to_string()));
                (class_path, vec![self.source_root.display().to_string()])
            }
        };
        Ok(Ready {
            main_class: self.class.clone(),
            class_path,
            source_paths,
            project_root: self.root.clone(),
            java_home: self.jdk.home.clone(),
        })
    }

    /// The folder the program runs in: the module's, which the tool runs it in, else the
    /// project's.
    pub fn working_dir(&self) -> &Path {
        match &self.source {
            Source::Module { module, .. } => &module.dir,
            Source::Plain { .. } => &self.root,
        }
    }
}

/// What testing a module needs, which is a JDK and the tool.
pub struct TestTools {
    /// The JDK the tool runs with.
    pub jdk: Jdk,
    /// The tool's program.
    pub program: PathBuf,
}

/// Finds the JDK and the build tool for the tests of the module in `dir`.
pub fn test_tools(dir: &Path, java_home: Option<&Path>) -> Result<TestTools, Problem> {
    let jdk = jdk::find(java_home, &Places::system()).ok_or(Problem::NoJdk)?;
    let tool = Tool::in_files(|name| dir.join(name).is_file())
        .ok_or_else(|| Problem::Other("This folder has no Maven or Gradle project.".to_owned()))?;
    let program = tool.program(dir).ok_or(Problem::NoTool(tool))?;
    Ok(TestTools { jdk, program })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with a fake JDK in it, and a project.
    struct Fixture {
        folder: tempfile::TempDir,
        jdk: Jdk,
    }

    fn fixture() -> Fixture {
        let folder = tempfile::tempdir().expect("folder");
        let home = folder.path().join("jdk");
        std::fs::create_dir_all(home.join("bin")).expect("bin");
        for program in ["java", "javac"] {
            std::fs::write(home.join("bin").join(jdk::exe(program)), "").expect("a program");
        }
        let jdk = Jdk::at(&home).expect("a jdk");
        Fixture { folder, jdk }
    }

    impl Fixture {
        fn write(&self, at: &str, text: &str) -> PathBuf {
            let path = self.folder.path().join("project").join(at);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("folders");
            std::fs::write(&path, text).expect("a file");
            path
        }

        fn root(&self) -> PathBuf {
            self.folder.path().join("project")
        }

        fn prepare(&self, file: &Path, tool: Option<&str>, kotlin: bool) -> Result<Plan, Problem> {
            let jdk = self.jdk.clone();
            let root = self.root();
            let cache = self.folder.path().join("cache");
            let compiler = self.folder.path().join("kotlinc");
            prepare_with(
                &Request {
                    file,
                    root: &root,
                    class: None,
                    java_home: None,
                    cache: &cache,
                },
                &Finders {
                    jdk: &move |_| Some(jdk.clone()),
                    tool: &|_, _| tool.map(PathBuf::from),
                    kotlin: &|| {
                        kotlin.then(|| Kotlin {
                            compiler: compiler.join("bin/kotlinc"),
                            home: compiler.clone(),
                        })
                    },
                },
            )
        }
    }

    const MAIN: &str = "package app;\nclass Main { public static void main(String[] a) {} }";

    #[test]
    fn a_java_file_with_no_build_file_is_compiled_by_javac() {
        let fixture = fixture();
        let file = fixture.write("src/app/Main.java", MAIN);
        let plan = fixture.prepare(&file, None, false).expect("a plan");
        let build = plan.builds[0].clone();
        assert!(build.program.ends_with(jdk::exe("javac")));
        assert_eq!(build.args[0], "-g");
        assert_eq!(build.cwd, fixture.root().join("src"));
        let ready = plan.finish().expect("ready");
        assert_eq!(ready.main_class, "app.Main");
        assert_eq!(
            ready.class_path[0],
            build.output.expect("classes").display().to_string()
        );
        assert_eq!(
            ready.source_paths,
            [fixture.root().join("src").display().to_string()]
        );
    }

    #[test]
    fn a_kotlin_file_with_no_build_file_is_compiled_by_kotlinc_with_its_library() {
        let fixture = fixture();
        let file = fixture.write("src/Main.kt", "fun main() {}");
        assert_eq!(
            fixture.prepare(&file, None, false).err(),
            Some(Problem::NoKotlin)
        );
        let plan = fixture.prepare(&file, None, true).expect("a plan");
        let build = plan.builds[0].clone();
        assert!(build.program.ends_with("kotlinc"));
        assert_eq!(plan.finish().expect("ready").main_class, "MainKt");
    }

    #[test]
    fn a_maven_or_gradle_project_is_built_by_its_tool() {
        let fixture = fixture();
        fixture.write("pom.xml", "<project/>");
        let file = fixture.write("src/main/java/app/Main.java", MAIN);
        let plan = fixture.prepare(&file, Some("mvn"), false).expect("a plan");
        let build = plan.builds[0].clone();
        assert_eq!(build.program, PathBuf::from("mvn"));
        assert_eq!(build.args, ["-q", "-B", "test-compile"]);
        assert_eq!(plan.working_dir(), fixture.root());
        assert_eq!(
            fixture.prepare(&file, None, false).err(),
            Some(Problem::NoTool(Tool::Maven))
        );

        fixture.write("build.gradle.kts", "");
        let plan = fixture
            .prepare(&file, Some("gradle"), false)
            .expect("a plan");
        assert!(plan.builds[0].args.contains(&"classes".to_owned()));
    }

    #[test]
    fn a_folder_of_java_and_kotlin_is_compiled_by_kotlinc_and_then_javac() {
        let fixture = fixture();
        let file = fixture.write("src/app/Main.kt", "package app\nfun main() {}");
        fixture.write("src/app/Helper.java", "package app;\nclass Helper {}");
        fixture.write(
            "src/app/more/Other.java",
            "package app.more;\nclass Other {}",
        );
        let mut plan = fixture.prepare(&file, None, true).expect("a plan");
        let [kotlin, java] = plan.builds.make_contiguous() else {
            panic!("two builds");
        };
        assert!(kotlin.program.ends_with("kotlinc"));
        assert!(java.program.ends_with(jdk::exe("javac")));
        let out = kotlin.output.clone().expect("classes");
        assert_eq!(java.output.as_ref(), Some(&out));
        // The Kotlin classes are on the class path of the Java that needs them, and both Java
        // sources are named.
        assert!(
            java.args
                .windows(2)
                .any(|pair| pair[0] == "-cp" && pair[1].starts_with(&out.display().to_string()))
        );
        let listed = java.args.last().expect("the argument file");
        let names = std::fs::read_to_string(listed.trim_start_matches('@')).expect("a file");
        assert!(names.contains("Helper.java") && names.contains("Other.java"));
        assert!(!names.contains("Main.kt"));
        // What runs has the output of both and the Kotlin library.
        assert_eq!(
            plan.finish().expect("ready").class_path[0],
            out.display().to_string()
        );
    }

    #[test]
    fn java_that_mentions_no_kotlin_needs_no_compiler_of_it() {
        let fixture = fixture();
        let file = fixture.write("src/app/Main.java", MAIN);
        fixture.write("src/app/Extra.kt", "package app\nclass Extra");
        // The folder has Kotlin, but there is no Kotlin compiler: javac goes on as it did.
        let plan = fixture.prepare(&file, None, false).expect("a plan");
        assert_eq!(plan.builds.len(), 1);
        assert!(plan.builds[0].program.ends_with(jdk::exe("javac")));
        // With one, Kotlin is compiled first.
        let plan = fixture.prepare(&file, None, true).expect("a plan");
        assert_eq!(plan.builds.len(), 2);
        assert!(plan.builds[0].program.ends_with("kotlinc"));
    }

    #[test]
    fn a_module_of_a_maven_project_with_siblings_is_built_from_the_parent_with_what_it_needs() {
        let fixture = fixture();
        fixture.write(
            "pom.xml",
            "<project><modules><module>core</module><module>app</module></modules></project>",
        );
        fixture.write("core/pom.xml", "<project/>");
        fixture.write(
            "app/pom.xml",
            "<project><artifactId>demo-app</artifactId></project>",
        );
        let file = fixture.write("app/src/main/java/app/Main.java", MAIN);
        let plan = fixture.prepare(&file, Some("mvn"), false).expect("a plan");
        let build = plan.builds[0].clone();
        assert_eq!(build.cwd, fixture.root());
        // The module is named by its artifact, so the spelling of the folder does not matter.
        assert_eq!(
            build.args,
            ["-q", "-B", "-pl", ":demo-app", "-am", "test-compile"]
        );
        // The program still runs in the folder of its own module.
        assert_eq!(plan.working_dir(), fixture.root().join("app"));
    }

    #[test]
    fn what_is_missing_is_told_in_words_with_a_way_to_get_it() {
        let fixture = fixture();
        let file = fixture.write("src/app/Main.java", MAIN);
        let none = prepare_with(
            &Request {
                file: &file,
                root: &fixture.root(),
                class: None,
                java_home: None,
                cache: fixture.folder.path(),
            },
            &Finders {
                jdk: &|_| None,
                tool: &|_, _| None,
                kotlin: &|| None,
            },
        );
        let advice = none.expect_err("no jdk").advice();
        assert_eq!(advice.title, "No JDK found");
        assert!(advice.body.contains("JAVA_HOME"));
        assert_eq!(advice.fix, Some(("Get a JDK", JDK_DOWNLOADS)));
        let maven = Problem::NoTool(Tool::Maven).advice();
        assert!(maven.body.contains("mvn"), "{}", maven.body);
        assert_eq!(
            maven.fix.map(|(_, url)| url),
            Some(Tool::Maven.download_page())
        );
        assert!(Problem::NoMain(file).advice().body.contains("mainClass"));
    }

    #[test]
    fn a_file_without_a_main_needs_a_class_named() {
        let fixture = fixture();
        let file = fixture.write("src/app/Util.java", "package app;\nclass Util {}");
        assert!(matches!(
            fixture.prepare(&file, None, false),
            Err(Problem::NoMain(_))
        ));
    }
}
