//! The language server of PowerShell, PowerShell Editor Services.
//!
//! It is not a program of its own: it is a module that a PowerShell runs, started by the script
//! `Start-EditorServices.ps1` that comes in its release archive, with the folder of the
//! archive as the place to find the modules that come with it (`PSScriptAnalyzer`, which it
//! formats and checks with, among them). So starting it takes two things that are looked for
//! apart, the PowerShell to run it with and the folder it was unpacked to, and a command line
//! that names both and the places it keeps its files.
//!
//! The decisions here are plain data in, plain data out: where things are, and what to run.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use crate::ServerConfig;

/// The name of the server.
pub const NAME: &str = "PowerShellEditorServices";

/// The language id the server is told its documents have.
pub const LANGUAGE_ID: &str = "powershell";

/// The folder of the release archive that holds the module of the server.
const MODULE: &str = "PowerShellEditorServices";

/// The script of the module that starts the server.
const SCRIPT: &str = "Start-EditorServices.ps1";

/// How the editor is named to the server.
const HOST_NAME: &str = "Vireo";

/// What an installation of PowerShell Editor Services is: the folder its release archive was
/// unpacked to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    /// The folder with the module of the server and the modules it brings beside it.
    pub folder: PathBuf,
}

impl Bundle {
    /// The script that starts the server.
    #[must_use]
    pub fn script(&self) -> PathBuf {
        self.folder.join(MODULE).join(SCRIPT)
    }
}

/// The bundle at `folder`, which is either the folder the archive was unpacked to or the folder
/// of the module inside it.
#[must_use]
pub fn bundle_at(folder: &Path, exists: &dyn Fn(&Path) -> bool) -> Option<Bundle> {
    let direct = Bundle {
        folder: folder.to_path_buf(),
    };
    if exists(&direct.script()) {
        return Some(direct);
    }
    // The module's own folder: the script is in it, and the bundle is the folder above.
    let parent = folder.parent()?;
    (folder.file_name()? == MODULE && exists(&folder.join(SCRIPT))).then(|| Bundle {
        folder: parent.to_path_buf(),
    })
}

/// The places an archive of the server may have been unpacked to without the user saying
/// where: a folder called `PowerShellEditorServices` in the user's home or in the folder
/// programs keep their data in, and in the folders shared by all users that only an administrator
/// can write to. `%ProgramData%` is not one: on Windows any user may create a folder in it, and
/// the script found there would run as whoever opens a PowerShell file.
#[must_use]
pub fn usual_folders() -> Vec<PathBuf> {
    let mut parents: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::home_dir() {
        parents.push(home.clone());
        if cfg!(windows) {
            parents.push(home.join("AppData").join("Local"));
        } else if cfg!(target_os = "macos") {
            parents.push(home.join("Library").join("Application Support"));
        } else {
            parents.push(home.join(".local").join("share"));
        }
    }
    for variable in ["LOCALAPPDATA", "XDG_DATA_HOME", "ProgramFiles"] {
        if let Some(value) = std::env::var_os(variable).filter(|value| !value.is_empty()) {
            parents.push(PathBuf::from(value));
        }
    }
    if !cfg!(windows) {
        parents.extend(["/usr/local/share", "/usr/share", "/opt"].map(PathBuf::from));
    }
    let mut folders: Vec<PathBuf> = Vec::new();
    for parent in parents {
        let folder = parent.join(MODULE);
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

/// The bundle the user named, else the first the usual places have.
#[must_use]
pub fn locate(
    configured: Option<&Path>,
    usual: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
) -> Option<Bundle> {
    if let Some(folder) = configured {
        // A place the user named is the only one: a wrong one is not made up for by another.
        return bundle_at(folder, exists);
    }
    usual.iter().find_map(|folder| bundle_at(folder, exists))
}

/// The folder the server keeps its logs and its report in, one that only the user can write to.
/// The folder for temporary files is shared by all the users of a machine, where another user
/// could have made the names the server writes to a folder or a link of their own.
#[must_use]
pub fn scratch_folder() -> Option<PathBuf> {
    scratch_in(&vireo_platform::config_dir()?)
}

/// The folder of the server's files in the configuration folder `config`, made if need be.
fn scratch_in(config: &Path) -> Option<PathBuf> {
    let folder = config.join("cache").join("powershell-editor-services");
    std::fs::create_dir_all(&folder).ok()?;
    Some(folder)
}

/// The PowerShell to run the server with: PowerShell 7, else the one that comes with Windows.
#[must_use]
pub fn host(which: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    which("pwsh").or_else(|| which("powershell"))
}

/// What names one start of a server in the file it reports in, so that servers started for
/// several folders do not share it. The names are used over again by the next run, which keeps
/// the files from piling up: they say how a server started, and nothing reads them.
fn start_id() -> u32 {
    static STARTS: AtomicU32 = AtomicU32::new(0);
    STARTS.fetch_add(1, Ordering::Relaxed)
}

/// How to start the server from `bundle` with the PowerShell `host`, keeping the files it writes
/// under `scratch`, which has to be a folder that exists.
///
/// The script is run by file, so nothing in a path is read as PowerShell code, and with the
/// profiles of the user off, so that what starts the server is the same on every machine.
#[must_use]
pub fn config(host: PathBuf, bundle: &Bundle, scratch: &Path) -> ServerConfig {
    let id = start_id();
    let path = |path: &Path| path.display().to_string();
    let args = [
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ]
    .map(str::to_owned)
    .into_iter()
    .chain([
        path(&bundle.script()),
        "-HostName".to_owned(),
        HOST_NAME.to_owned(),
        "-HostProfileId".to_owned(),
        HOST_NAME.to_owned(),
        "-HostVersion".to_owned(),
        env!("CARGO_PKG_VERSION").to_owned(),
        "-BundledModulesPath".to_owned(),
        path(&bundle.folder),
        "-LogPath".to_owned(),
        path(&scratch.join("powershell-editor-services-logs")),
        "-LogLevel".to_owned(),
        "Warning".to_owned(),
        "-SessionDetailsPath".to_owned(),
        path(&scratch.join(format!("powershell-editor-services-{id}.json"))),
        "-Stdio".to_owned(),
    ])
    .collect();
    ServerConfig {
        name: NAME.to_owned(),
        command: host,
        args,
        language_ids: vec![LANGUAGE_ID.to_owned()],
    }
}

/// The settings the server is configured with: how a script is formatted, which the server
/// has no usable defaults for. They are the style most PowerShell is written in, with the
/// opening brace at the end of a line and a space before each of the brackets and operators.
#[must_use]
pub fn settings() -> Value {
    json!({
        "powershell": {
            "codeFormatting": {
                "preset": "Custom",
                "openBraceOnSameLine": true,
                "newLineAfterOpenBrace": true,
                "newLineAfterCloseBrace": true,
                "pipelineIndentationStyle": "NoIndentation",
                "whitespaceBeforeOpenBrace": true,
                "whitespaceBeforeOpenParen": true,
                "whitespaceAroundOperator": true,
                "whitespaceAfterSeparator": true,
                "whitespaceInsideBrace": true,
                "whitespaceAroundPipe": true,
                "ignoreOneLineBlock": true,
                "alignPropertyValuePairs": true,
                "useConstantStrings": false,
                "trimWhitespaceAroundPipe": false,
            },
            "scriptAnalysis": { "enable": true },
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn exists_in(files: &HashSet<PathBuf>) -> impl Fn(&Path) -> bool + '_ {
        move |path| files.contains(path)
    }

    fn files(paths: &[&str]) -> HashSet<PathBuf> {
        paths.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_bundle_is_the_folder_the_archive_was_unpacked_to_or_the_module_inside_it() {
        let installed = files(&["/b/PowerShellEditorServices/Start-EditorServices.ps1"]);
        let exists = exists_in(&installed);
        let expected = Some(Bundle {
            folder: PathBuf::from("/b"),
        });
        assert_eq!(bundle_at(Path::new("/b"), &exists), expected);
        assert_eq!(
            bundle_at(Path::new("/b/PowerShellEditorServices"), &exists),
            expected
        );
        assert_eq!(bundle_at(Path::new("/elsewhere"), &exists), None);
        // A folder of the same name that has no script is not the module.
        let empty = files(&[]);
        assert_eq!(
            bundle_at(Path::new("/b/PowerShellEditorServices"), &exists_in(&empty)),
            None
        );
    }

    #[test]
    fn the_place_the_user_names_is_the_only_one_looked_in() {
        let installed = files(&[
            "/usual/PowerShellEditorServices/Start-EditorServices.ps1",
            "/named/PowerShellEditorServices/Start-EditorServices.ps1",
        ]);
        let exists = exists_in(&installed);
        let usual = [PathBuf::from("/usual")];
        assert_eq!(
            locate(Some(Path::new("/named")), &usual, &exists),
            Some(Bundle {
                folder: PathBuf::from("/named")
            })
        );
        assert_eq!(locate(Some(Path::new("/wrong")), &usual, &exists), None);
        assert_eq!(
            locate(None, &usual, &exists),
            Some(Bundle {
                folder: PathBuf::from("/usual")
            })
        );
        assert_eq!(locate(None, &[], &exists), None);
    }

    #[test]
    fn the_usual_places_are_each_called_after_the_module() {
        let folders = usual_folders();
        assert_ne!(folders.len(), 0);
        for folder in &folders {
            assert_eq!(
                folder.file_name().and_then(|name| name.to_str()),
                Some(MODULE)
            );
        }
        let unique: HashSet<&PathBuf> = folders.iter().collect();
        assert_eq!(unique.len(), folders.len());
    }

    #[test]
    fn a_folder_that_any_user_may_write_to_is_not_a_usual_place() {
        let Some(shared) = std::env::var_os("ProgramData").map(PathBuf::from) else {
            return;
        };
        for folder in usual_folders() {
            assert!(!folder.starts_with(&shared), "{}", folder.display());
        }
    }

    #[test]
    fn the_files_of_the_server_are_kept_in_the_configuration_folder_of_the_user() {
        let config = tempfile::tempdir().expect("folder");
        let scratch = scratch_in(config.path()).expect("made");
        assert!(scratch.is_dir());
        assert!(scratch.starts_with(config.path()));
        // Made again, it is the same folder.
        assert_eq!(scratch_in(config.path()), Some(scratch));
    }

    #[test]
    fn powershell_seven_is_run_before_the_one_that_comes_with_windows() {
        let both = |name: &str| Some(PathBuf::from(format!("/bin/{name}")));
        assert_eq!(host(&both), Some(PathBuf::from("/bin/pwsh")));
        let old = |name: &str| (name == "powershell").then(|| PathBuf::from("/bin/powershell"));
        assert_eq!(host(&old), Some(PathBuf::from("/bin/powershell")));
        assert_eq!(host(&|_| None), None);
    }

    #[test]
    fn the_command_line_runs_the_script_of_the_bundle_over_standard_streams() {
        let bundle = Bundle {
            folder: PathBuf::from("/b i/bundle"),
        };
        let config = config(PathBuf::from("/bin/pwsh"), &bundle, Path::new("/tmp"));
        assert_eq!(config.name, NAME);
        assert_eq!(config.command, Path::new("/bin/pwsh"));
        assert_eq!(config.language_ids, ["powershell"]);
        let args = &config.args;
        // Run by file, with no profile and nothing that waits for an answer.
        let file = args.iter().position(|arg| arg == "-File").expect("a file");
        assert_eq!(
            args[..file],
            [
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass"
            ]
        );
        assert_eq!(
            Path::new(&args[file + 1]),
            Path::new("/b i/bundle/PowerShellEditorServices/Start-EditorServices.ps1")
        );
        // The rest are the parameters of the script, a value after each name but the switch.
        let after = |name: &str| {
            let at = args.iter().position(|arg| arg == name).expect(name);
            args[at + 1].clone()
        };
        assert_eq!(after("-HostName"), "Vireo");
        assert_eq!(after("-HostVersion"), env!("CARGO_PKG_VERSION"));
        assert_eq!(
            Path::new(&after("-BundledModulesPath")),
            Path::new("/b i/bundle")
        );
        assert_eq!(after("-LogLevel"), "Warning");
        assert!(Path::new(&after("-LogPath")).starts_with("/tmp"));
        assert!(Path::new(&after("-SessionDetailsPath")).starts_with("/tmp"));
        assert_eq!(args.last().map(String::as_str), Some("-Stdio"));
    }

    #[test]
    fn servers_started_for_several_folders_do_not_share_the_file_they_report_in() {
        let bundle = Bundle {
            folder: PathBuf::from("/b"),
        };
        let session = |config: &ServerConfig| {
            let at = config
                .args
                .iter()
                .position(|arg| arg == "-SessionDetailsPath")
                .expect("session path");
            config.args[at + 1].clone()
        };
        let first = config(PathBuf::from("pwsh"), &bundle, Path::new("/tmp"));
        let second = config(PathBuf::from("pwsh"), &bundle, Path::new("/tmp"));
        assert_ne!(session(&first), session(&second));
    }

    #[test]
    fn the_server_is_told_how_to_format_in_the_section_it_reads() {
        let settings = settings();
        let formatting = &settings["powershell"]["codeFormatting"];
        assert_eq!(formatting["preset"], "Custom");
        assert_eq!(formatting["openBraceOnSameLine"], true);
    }
}
