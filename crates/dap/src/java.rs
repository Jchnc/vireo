//! Debugging Java.
//!
//! The Java debugger is a plugin of Eclipse's Java language server (`jdtls`), which loads it
//! from the `bundles` of its handshake. The plugin answers commands that the editor sends to
//! the language server: which classes have a `main`, which folders hold the classes of a
//! project, and, to begin with, to start a debug server of its own, whose port the editor
//! connects to as it does to any adapter. This module has the names of those commands, reads
//! what they answer and finds the plugin; the editor sends them.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::DapError;

/// The command that lists the classes that have a `main`; it takes the folder or the file.
pub const RESOLVE_MAIN_CLASS: &str = "vscode.java.resolveMainClass";

/// The command that tells where the classes and the libraries of a class are; it takes the
/// class and its project.
pub const RESOLVE_CLASSPATH: &str = "vscode.java.resolveClasspath";

/// The command that starts a debug server and answers with its port.
pub const START_SESSION: &str = "vscode.java.startDebugSession";

/// The variable that names the plugin, or the folder that has it.
pub const PLUGIN_VAR: &str = "VIREO_JAVA_DEBUG_PLUGIN";

/// How the file of the plugin begins.
const PLUGIN_PREFIX: &str = "com.microsoft.java.debug.plugin";

/// What the language server is started with so that it loads the plugin.
pub fn initialization_options(plugin: &Path) -> Value {
    json!({ "bundles": [plugin] })
}

/// The jar of the plugin, looked for where it is likely to be: where [`PLUGIN_VAR`] says, the
/// `java-debug` folder of Vireo's configuration, and the extension of VS Code that has it. The
/// newest is taken when several are there.
pub fn find_plugin(config_dir: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    let named = std::env::var_os(PLUGIN_VAR).map(PathBuf::from);
    find_plugin_named(named.as_deref(), config_dir, home)
}

fn find_plugin_named(
    named: Option<&Path>,
    config_dir: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(named) = named {
        if named.is_file() {
            return Some(named.to_path_buf());
        }
        if let Some(found) = plugin_in(named) {
            return Some(found);
        }
    }
    if let Some(found) = config_dir.and_then(|dir| plugin_in(&dir.join("java-debug"))) {
        return Some(found);
    }
    let extensions = home?.join(".vscode").join("extensions");
    let mut folders: Vec<PathBuf> = std::fs::read_dir(extensions)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                name.to_string_lossy()
                    .starts_with("vscjava.vscode-java-debug")
            })
        })
        .collect();
    folders.sort();
    folders
        .iter()
        .rev()
        .find_map(|folder| plugin_in(&folder.join("server")))
}

/// The newest jar of the plugin in `folder`.
fn plugin_in(folder: &Path) -> Option<PathBuf> {
    let mut jars: Vec<PathBuf> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("jar"))
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(PLUGIN_PREFIX))
        })
        .collect();
    jars.sort();
    jars.pop()
}

/// A class that has a `main`, as the plugin lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainClass {
    /// The name of the class, with its package.
    pub name: String,
    /// The project of the language server that has it.
    pub project: String,
    /// The file it is in.
    pub file: Option<PathBuf>,
}

/// The classes that have a `main` in the answer to [`RESOLVE_MAIN_CLASS`].
pub fn main_classes(answer: &Value) -> Vec<MainClass> {
    answer
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(MainClass {
                name: entry.get("mainClass")?.as_str()?.to_owned(),
                project: entry
                    .get("projectName")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                file: entry
                    .get("filePath")
                    .and_then(Value::as_str)
                    .map(PathBuf::from),
            })
        })
        .collect()
}

/// The class to debug: `wanted` by its name, else the one in `file`, else the only one there
/// is. `None` when the list is empty, which is what the language server answers until it has
/// read the project, so the question is asked again.
pub fn pick_main_class(
    classes: &[MainClass],
    file: Option<&Path>,
    wanted: Option<&str>,
) -> Result<Option<MainClass>, DapError> {
    if classes.is_empty() {
        return Ok(None);
    }
    let same_file = |class: &MainClass| match (&class.file, file) {
        (Some(class), Some(file)) => same_path(class, file),
        _ => false,
    };
    let found = match (wanted, file) {
        (Some(name), _) => classes.iter().find(|class| class.name == name),
        (None, Some(_)) => classes.iter().find(|class| same_file(class)),
        (None, None) if classes.len() == 1 => classes.first(),
        (None, None) => None,
    };
    found.cloned().map(Some).ok_or_else(|| {
        let names: Vec<&str> = classes.iter().map(|class| class.name.as_str()).collect();
        DapError::Config(match wanted {
            Some(name) => format!(
                "The Java project has no class \"{name}\" with a main method; it has {}.",
                names.join(", ")
            ),
            None => format!(
                "Name the class to debug with \"mainClass\"; these have a main method: {}.",
                names.join(", ")
            ),
        })
    })
}

/// Whether `a` and `b` are the same file, however the slashes and the case are written.
fn same_path(a: &Path, b: &Path) -> bool {
    let plain = |path: &Path| path.to_string_lossy().replace('\\', "/").to_lowercase();
    plain(a) == plain(b)
}

/// Where a class finds the libraries and the classes it needs: the folders and jars of the
/// module path, and of the class path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClassPaths {
    /// The modules.
    pub modules: Vec<String>,
    /// The classes and the libraries.
    pub classes: Vec<String>,
}

/// The paths in the answer to [`RESOLVE_CLASSPATH`], which has the module path and then the
/// class path.
pub fn class_paths(answer: &Value) -> Result<ClassPaths, DapError> {
    let list = |at: usize| -> Option<Vec<String>> {
        answer
            .get(at)?
            .as_array()?
            .iter()
            .map(|path| path.as_str().map(str::to_owned))
            .collect()
    };
    match (list(0), list(1)) {
        (Some(modules), Some(classes)) => Ok(ClassPaths { modules, classes }),
        _ => Err(DapError::Config(
            "The Java language server did not say where the classes of the project are.".to_owned(),
        )),
    }
}

/// The port in the answer to [`START_SESSION`].
pub fn session_port(answer: &Value) -> Result<u16, DapError> {
    answer
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .ok_or_else(|| {
            DapError::Config("The Java debugger did not say where it listens.".to_owned())
        })
}

/// What the plugin wants as a program's arguments: one text, as a shell would split it.
pub fn arguments_text(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains([' ', '\t', '"']) {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a language server answered, recorded with jdtls 1.64 and java-debug 0.53.
    fn recorded_classes() -> Value {
        json!([{
            "mainClass": "Main",
            "projectName": "proj_29de0497",
            "filePath": "C:\\work\\src\\Main.java"
        }, {
            "mainClass": "app.Tool",
            "projectName": "proj_29de0497",
            "filePath": "C:\\work\\src\\app\\Tool.java"
        }])
    }

    #[test]
    fn the_classes_with_a_main_are_read_from_the_answer() {
        let classes = main_classes(&recorded_classes());
        assert_eq!(classes.len(), 2);
        assert_eq!(classes[1].name, "app.Tool");
        assert_eq!(classes[1].project, "proj_29de0497");
        assert_eq!(
            classes[1].file,
            Some(PathBuf::from("C:\\work\\src\\app\\Tool.java"))
        );
        assert_eq!(main_classes(&json!(null)), Vec::new());
        assert_eq!(main_classes(&json!({"code": -32601})), Vec::new());
    }

    #[test]
    fn the_class_is_the_one_named_then_the_one_in_the_file() {
        let classes = main_classes(&recorded_classes());
        let named = pick_main_class(&classes, None, Some("app.Tool")).expect("found");
        assert_eq!(named.expect("a class").name, "app.Tool");
        // The file is compared however its slashes and its case are written.
        let file = Path::new("c:/WORK/src/Main.java");
        let in_file = pick_main_class(&classes, Some(file), None).expect("found");
        assert_eq!(in_file.expect("a class").name, "Main");
        let one = pick_main_class(&classes[..1], None, None).expect("found");
        assert_eq!(one.expect("a class").name, "Main");
    }

    #[test]
    fn an_empty_list_is_asked_for_again_and_a_wrong_name_is_an_error() {
        assert_eq!(pick_main_class(&[], None, Some("Main")), Ok(None));
        let classes = main_classes(&recorded_classes());
        let err = pick_main_class(&classes, None, Some("Nope")).expect_err("no such class");
        assert!(err.to_string().contains("no class \"Nope\""), "{err}");
        let err = pick_main_class(&classes, None, None).expect_err("two classes");
        assert!(err.to_string().contains("mainClass"), "{err}");
        let other = Path::new("C:/work/src/Other.java");
        assert!(pick_main_class(&classes, Some(other), None).is_err());
    }

    #[test]
    fn the_class_paths_are_the_module_path_then_the_class_path() {
        let answer = json!([[], ["C:\\data\\proj\\bin", "C:\\libs\\a.jar"]]);
        let paths = class_paths(&answer).expect("paths");
        assert_eq!(paths.modules, Vec::<String>::new());
        assert_eq!(paths.classes, ["C:\\data\\proj\\bin", "C:\\libs\\a.jar"]);
        assert!(class_paths(&json!([[]])).is_err());
        assert!(class_paths(&json!({"message": "no project"})).is_err());
    }

    #[test]
    fn the_port_is_a_number_that_is_one() {
        assert_eq!(session_port(&json!(51134)), Ok(51134));
        assert!(session_port(&json!(70000)).is_err());
        assert!(session_port(&json!("51134")).is_err());
    }

    #[test]
    fn arguments_are_one_text_with_the_ones_that_have_spaces_quoted() {
        let args = ["-v".to_owned(), "two words".to_owned(), String::new()];
        assert_eq!(arguments_text(&args), "-v \"two words\" \"\"");
        assert_eq!(arguments_text(&[]), "");
    }

    #[test]
    fn the_plugin_is_found_by_name_in_the_places_it_is_kept() {
        let dir = tempfile::tempdir().expect("folder");
        let home = dir.path().join("home");
        let server = home
            .join(".vscode")
            .join("extensions")
            .join("vscjava.vscode-java-debug-0.58.0")
            .join("server");
        std::fs::create_dir_all(&server).expect("folders");
        std::fs::write(
            server.join("com.microsoft.java.debug.plugin-0.53.1.jar"),
            "",
        )
        .expect("jar");
        std::fs::write(server.join("readme.txt"), "").expect("file");
        let found = find_plugin_named(None, None, Some(&home)).expect("found");
        assert!(found.ends_with("com.microsoft.java.debug.plugin-0.53.1.jar"));
        // Vireo's own folder comes before VS Code's.
        let own = dir.path().join("config").join("java-debug");
        std::fs::create_dir_all(&own).expect("folder");
        std::fs::write(own.join("com.microsoft.java.debug.plugin-0.53.2.jar"), "").expect("jar");
        let config = dir.path().join("config");
        let found = find_plugin_named(None, Some(&config), Some(&home)).expect("found");
        assert!(found.ends_with("com.microsoft.java.debug.plugin-0.53.2.jar"));
        assert!(find_plugin_named(None, None, None).is_none());
        // A file that is named is the plugin, and so is the folder it is in.
        let named = dir.path().join("named");
        std::fs::create_dir_all(&named).expect("folder");
        let jar = named.join("com.microsoft.java.debug.plugin-1.jar");
        std::fs::write(&jar, "").expect("jar");
        assert_eq!(find_plugin_named(Some(&jar), None, None), Some(jar.clone()));
        assert_eq!(find_plugin_named(Some(&named), None, None), Some(jar));
    }

    #[test]
    fn the_language_server_is_told_to_load_the_plugin() {
        let options = initialization_options(Path::new("a/plugin.jar"));
        assert_eq!(options, json!({"bundles": ["a/plugin.jar"]}));
    }
}
