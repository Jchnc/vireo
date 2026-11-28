//! Asking Maven and Gradle for the libraries a project runs with, and keeping the answer until
//! the project's build files change.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::build::{Module, Tool};
use crate::jdk::Jdk;

/// How long a build tool gets to say where the libraries are: the first time it may download
/// them.
const LIMIT: Duration = Duration::from_secs(600);

/// Where a project's classes and libraries are, and its sources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Libraries {
    /// The folders and jars classes are loaded from, the project's own first.
    pub class_path: Vec<String>,
    /// The folders that hold the sources.
    pub source_paths: Vec<String>,
}

/// The script Gradle runs to say what the classes of a project are. It adds a task to every
/// project, which prints the class path and the source folders of its main and test sources.
pub const GRADLE_SCRIPT: &str = r"allprojects {
    tasks.register('vireoClasspath') {
        doLast {
            def sets = project.extensions.findByName('sourceSets')
            if (sets == null) { return }
            def classes = new LinkedHashSet()
            def sources = new LinkedHashSet()
            ['main', 'test'].each { name ->
                def set = sets.findByName(name)
                if (set != null) {
                    classes.addAll(set.output.files)
                    classes.addAll(set.runtimeClasspath.files)
                    sources.addAll(set.allSource.srcDirs)
                }
            }
            println 'VIREO_CP=' + classes.join(File.pathSeparator)
            println 'VIREO_SRC=' + sources.join(File.pathSeparator)
        }
    }
}
";

/// The script that makes Gradle's test tasks wait for a debugger on `port`.
pub fn gradle_debug_script(port: u16) -> String {
    format!(
        "allprojects {{\n    tasks.withType(Test).configureEach {{\n        debug = true\n        debugOptions {{\n            enabled = true\n            host = '127.0.0.1'\n            port = {port}\n            server = true\n            suspend = true\n        }}\n    }}\n}}\n"
    )
}

/// Reads what the Gradle script printed.
pub fn parse_gradle(output: &str) -> Libraries {
    let split = |value: &str| {
        value
            .split(if cfg!(windows) { ';' } else { ':' })
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut libraries = Libraries::default();
    for line in output.lines() {
        if let Some(value) = line.trim().strip_prefix("VIREO_CP=") {
            for path in split(value) {
                if !libraries.class_path.contains(&path) {
                    libraries.class_path.push(path);
                }
            }
        } else if let Some(value) = line.trim().strip_prefix("VIREO_SRC=") {
            for path in split(value) {
                if !libraries.source_paths.contains(&path) {
                    libraries.source_paths.push(path);
                }
            }
        }
    }
    libraries
}

/// What a fingerprint is made of: the build files of a module and of the folders around it.
fn fingerprint(module: &Module) -> String {
    let mut hasher = DefaultHasher::new();
    module.dir.hash(&mut hasher);
    let mut dir = Some(module.dir.as_path());
    for _ in 0..4 {
        let Some(current) = dir else { break };
        for name in [
            "pom.xml",
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
            "gradle.properties",
            "gradle/libs.versions.toml",
        ] {
            if let Ok(meta) = std::fs::metadata(current.join(name)) {
                name.hash(&mut hasher);
                meta.len().hash(&mut hasher);
                meta.modified().ok().hash(&mut hasher);
            }
        }
        dir = current.parent();
    }
    format!("{:016x}", hasher.finish())
}

/// The libraries of `module`, from the cache in `cache` when the build files did not change since
/// they were asked for, else from the tool at `program`, which may take a while. A cached
/// answer whose folders or jars are gone is asked for again.
pub fn libraries(
    module: &Module,
    program: &Path,
    jdk: &Jdk,
    cache: &Path,
) -> Result<Libraries, String> {
    let file = cache.join(format!("classpath-{}.json", fingerprint(module)));
    if let Some(known) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str::<Libraries>(&text).ok())
        .filter(|known| {
            // The jars are still there; the folders of classes are made by builds.
            known
                .class_path
                .iter()
                .filter(|path| {
                    Path::new(path)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
                })
                .all(|path| Path::new(path).exists())
        })
    {
        return Ok(known);
    }
    let found = match module.tool {
        Tool::Maven => maven(module, program, jdk, cache)?,
        Tool::Gradle => gradle(module, program, jdk, cache)?,
    };
    if let Ok(text) = serde_json::to_string(&found) {
        let _ = std::fs::create_dir_all(cache);
        let _ = std::fs::write(&file, text);
    }
    Ok(found)
}

/// The folders of Java and Kotlin sources that a module of Maven has.
fn maven_sources(dir: &Path) -> impl Iterator<Item = String> {
    [
        "src/main/java",
        "src/main/kotlin",
        "src/test/java",
        "src/test/kotlin",
    ]
    .into_iter()
    .map(|sub| dir.join(sub))
    .filter(|dir| dir.is_dir())
    .map(|dir| dir.display().to_string())
}

/// The sources of the modules of the same project that `class_path` holds the classes of: the
/// `target/classes` of a sibling a module depends on, when the project's own build made them.
fn sibling_sources(class_path: &[String]) -> Vec<String> {
    class_path
        .iter()
        .filter_map(|entry| {
            let classes = Path::new(entry);
            let module = classes.parent()?.parent()?;
            (classes.ends_with("target/classes") && module.join("pom.xml").is_file())
                .then(|| module.to_path_buf())
        })
        .flat_map(|module| maven_sources(&module).collect::<Vec<_>>())
        .collect()
}

fn maven(module: &Module, program: &Path, jdk: &Jdk, cache: &Path) -> Result<Libraries, String> {
    let _ = std::fs::create_dir_all(cache);
    let out = cache.join(format!("maven-{}.cp", fingerprint(module)));
    let _ = std::fs::remove_file(&out);
    // A module built with its siblings finds them by building them in the same run, and the last
    // module that run prints the class path of is the one asked for: the siblings come first.
    let (cwd, select) = module.build_place();
    let mut args = vec!["-q".to_owned(), "-B".to_owned()];
    args.extend(select);
    if module.reactor.is_some() {
        args.push("compile".to_owned());
    }
    args.extend([
        "dependency:build-classpath".to_owned(),
        format!("-Dmdep.outputFile={}", out.display()),
        "-Dmdep.includeScope=test".to_owned(),
    ]);
    capture(program, &args, &cwd, jdk)?;
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let mut libraries = Libraries::default();
    for sub in ["target/classes", "target/test-classes"] {
        libraries
            .class_path
            .push(module.dir.join(sub).display().to_string());
    }
    libraries.class_path.extend(
        text.trim()
            .split(if cfg!(windows) { ';' } else { ':' })
            .filter(|part| !part.is_empty())
            .map(str::to_owned),
    );
    libraries.source_paths.extend(maven_sources(&module.dir));
    let siblings = sibling_sources(&libraries.class_path);
    libraries.source_paths.extend(siblings);
    Ok(libraries)
}

fn gradle(module: &Module, program: &Path, jdk: &Jdk, cache: &Path) -> Result<Libraries, String> {
    let _ = std::fs::create_dir_all(cache);
    let script = cache.join("vireo-classpath.gradle");
    std::fs::write(&script, GRADLE_SCRIPT).map_err(|error| error.to_string())?;
    let args = [
        "-q".to_owned(),
        "--console=plain".to_owned(),
        "-I".to_owned(),
        script.display().to_string(),
        "vireoClasspath".to_owned(),
    ];
    let output = capture(program, &args, &module.dir, jdk)?;
    let libraries = parse_gradle(&output);
    if libraries.class_path.is_empty() {
        return Err("Gradle did not say where the classes of the project are. Does it apply the java plugin?".to_owned());
    }
    Ok(libraries)
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Reads a stream of a process to its end on a thread of its own.
fn drain(stream: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            let _ = stream.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Runs a build tool and gives what it printed; the tail of its error output when it fails.
fn capture(program: &Path, args: &[String], dir: &Path, jdk: &Jdk) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(dir)
        .env("JAVA_HOME", &jdk.home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("{} could not be started: {error}", program.display()))?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > LIMIT => {
                let _ = child.kill();
                return Err("The build tool took too long to answer.".to_owned());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(error) => return Err(error.to_string()),
        }
    };
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();
    if status.success() {
        Ok(out)
    } else {
        let tail: Vec<&str> = err
            .lines()
            .chain(out.lines())
            .filter(|line| !line.trim().is_empty())
            .collect();
        let start = tail.len().saturating_sub(8);
        Err(tail[start..].join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_gradle_printed_is_read_without_repeats() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let text = format!(
            "> Task :vireoClasspath\nVIREO_CP=a{sep}b{sep}a\nVIREO_SRC=src{sep}\nnoise\nVIREO_CP=c\n"
        );
        let found = parse_gradle(&text);
        assert_eq!(found.class_path, ["a", "b", "c"]);
        assert_eq!(found.source_paths, ["src"]);
        assert_eq!(parse_gradle("nothing"), Libraries::default());
    }

    #[test]
    fn the_debug_script_gives_the_tests_the_port() {
        let script = gradle_debug_script(5007);
        assert!(script.contains("port = 5007"));
        assert!(script.contains("suspend = true"));
        assert!(GRADLE_SCRIPT.contains("vireoClasspath"));
    }

    #[test]
    fn the_fingerprint_changes_when_a_build_file_does() {
        let folder = tempfile::tempdir().expect("folder");
        let module = Module::alone(folder.path().to_path_buf(), Tool::Maven);
        let empty = fingerprint(&module);
        std::fs::write(folder.path().join("pom.xml"), "<project/>").expect("a pom");
        let one = fingerprint(&module);
        assert_ne!(empty, one);
        std::fs::write(folder.path().join("pom.xml"), "<project><x/></project>").expect("a pom");
        assert_ne!(one, fingerprint(&module));
    }

    #[test]
    fn a_cached_answer_is_used_while_the_build_files_stay() {
        let folder = tempfile::tempdir().expect("folder");
        let module = Module::alone(folder.path().to_path_buf(), Tool::Maven);
        std::fs::write(folder.path().join("pom.xml"), "<project/>").expect("a pom");
        let cache = folder.path().join("cache");
        std::fs::create_dir_all(&cache).expect("cache");
        let known = Libraries {
            class_path: vec![folder.path().display().to_string()],
            source_paths: vec!["src".to_owned()],
        };
        let file = cache.join(format!("classpath-{}.json", fingerprint(&module)));
        std::fs::write(&file, serde_json::to_string(&known).expect("json")).expect("cache file");
        let jdk = Jdk {
            home: folder.path().to_path_buf(),
            major: None,
        };
        // No tool is run: the program does not exist.
        let found = libraries(&module, Path::new("missing-tool"), &jdk, &cache).expect("cached");
        assert_eq!(found, known);
    }
}
