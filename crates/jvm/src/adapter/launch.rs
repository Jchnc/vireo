//! What a `launch` request asks for, and starting the program with the debug agent.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde_json::Value;

use super::Msg;
use crate::jdk::{self, Jdk, Places};

/// What the editor asks to run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// The class whose `main` runs.
    pub main_class: String,
    /// The folders and jars classes and libraries are loaded from.
    pub class_path: Vec<String>,
    /// Options for the virtual machine.
    pub vm_args: Vec<String>,
    /// The arguments of the program.
    pub args: Vec<String>,
    /// The folder it runs in.
    pub cwd: Option<PathBuf>,
    /// The environment variables to add.
    pub env: BTreeMap<String, String>,
    /// The JDK to run with.
    pub java_home: Option<PathBuf>,
    /// The folders the sources are in.
    pub source_paths: Vec<PathBuf>,
    /// Where the program's input and output are: `internalConsole` or a terminal.
    pub console: String,
    /// Whether to stop in `main` before it does anything.
    pub stop_on_entry: bool,
    /// The folder of the project, which the sources are looked for in.
    pub project_root: Option<PathBuf>,
}

fn strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        Some(Value::String(text)) => split_words(text),
        _ => Vec::new(),
    }
}

/// Splits `text` into words the way a shell would, keeping what is quoted together.
pub fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut started = false;
    for ch in text.chars() {
        match (ch, quote) {
            ('"' | '\'', None) => {
                quote = Some(ch);
                started = true;
            }
            (ch, Some(open)) if ch == open => quote = None,
            (ch, None) if ch.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (ch, _) => {
                current.push(ch);
                started = true;
            }
        }
    }
    if started {
        words.push(current);
    }
    words
}

impl Settings {
    /// Reads the arguments of a `launch` request.
    pub fn read(arguments: &Value) -> Result<Self, String> {
        let text = |name: &str| arguments.get(name).and_then(Value::as_str);
        let main_class = text("mainClass")
            .filter(|class| !class.is_empty())
            .ok_or("The launch configuration has no mainClass.")?
            .to_owned();
        let mut class_path = strings(arguments.get("classPaths"));
        class_path.extend(strings(arguments.get("classpath")));
        Ok(Self {
            main_class,
            class_path,
            vm_args: strings(arguments.get("vmArgs")),
            args: strings(arguments.get("args")),
            cwd: text("cwd").filter(|cwd| !cwd.is_empty()).map(PathBuf::from),
            env: arguments
                .get("env")
                .and_then(Value::as_object)
                .map(|env| {
                    env.iter()
                        .filter_map(|(name, value)| {
                            Some((name.clone(), value.as_str()?.to_owned()))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            java_home: text("javaHome").map(PathBuf::from),
            source_paths: strings(arguments.get("sourcePaths"))
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            console: text("console").unwrap_or("internalConsole").to_owned(),
            stop_on_entry: arguments
                .get("stopOnEntry")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            project_root: text("projectRoot").map(PathBuf::from),
        })
    }

    /// The JDK the program runs with, or what to tell people when there is none.
    pub fn jdk(&self) -> Result<Jdk, String> {
        jdk::find(self.java_home.as_deref(), &Places::system())
            .ok_or_else(|| "No Java was found. Install a JDK, or set JAVA_HOME to one.".to_owned())
    }

    /// The agent option that makes the machine connect to the debugger, which listens at
    /// `address`, and wait there for it. The machine is the one that connects: a port it
    /// listened on instead could be taken by another program, and the debugger would
    /// command that.
    pub fn agent(address: &str) -> String {
        format!("-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address={address}")
    }

    /// The command line of the program with `agent`, as words; the class path goes to a file
    /// when it is long, since a command line is short on some systems.
    pub fn command_line(&self, agent: &str, argfile: Option<&Path>) -> Vec<String> {
        let mut words = vec![
            agent.to_owned(),
            "-Dfile.encoding=UTF-8".to_owned(),
            "-Dstdout.encoding=UTF-8".to_owned(),
            "-Dstderr.encoding=UTF-8".to_owned(),
        ];
        words.extend(self.vm_args.iter().cloned());
        let separator = if cfg!(windows) { ";" } else { ":" };
        if !self.class_path.is_empty() {
            let joined = self.class_path.join(separator);
            if let Some(file) = argfile {
                words.push(format!("@{}", file.display()));
            } else {
                words.push("-cp".to_owned());
                words.push(joined);
            }
        }
        words.push(self.main_class.clone());
        words.extend(self.args.iter().cloned());
        words
    }

    /// The text of an argument file that holds the class path: JDK 9 and later read the
    /// options in it as if they were on the command line.
    pub fn class_path_file(&self) -> String {
        let separator = if cfg!(windows) { ";" } else { ":" };
        let joined = self.class_path.join(separator).replace('\\', "\\\\");
        format!("-cp \"{joined}\"\n")
    }

    /// Whether the class path is too long to go on a command line.
    pub fn needs_argfile(&self) -> bool {
        self.class_path
            .iter()
            .map(|path| path.len() + 1)
            .sum::<usize>()
            > 6000
    }
}

/// A program the adapter started.
pub struct Process {
    child: Child,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// How long the program gets to connect to the debugger.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the program gets to connect when the editor starts it in a terminal, where the
/// person may be asked something first.
pub const TERMINAL_TIMEOUT: Duration = Duration::from_secs(60);

/// Writes `text`, the options of the program that are too long for its command line, to a
/// new file of its own that only this user can read; the file is removed with its handle.
pub fn write_argfile(text: &str) -> Option<tempfile::TempPath> {
    let mut file = tempfile::Builder::new()
        .prefix("vireo-java-")
        .suffix(".args")
        .tempfile()
        .ok()?;
    std::io::Write::write_all(&mut file, text.as_bytes()).ok()?;
    Some(file.into_temp_path())
}

/// Starts `java` with the words of `settings`, in its folder; the lines it prints go to `tx`
/// as output.
pub fn start(
    jdk: &Jdk,
    settings: &Settings,
    words: &[String],
    tx: &Sender<Msg>,
) -> Result<Process, String> {
    let mut command = Command::new(jdk.java());
    command
        .args(words)
        .envs(&settings.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &settings.cwd {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(|error| {
        format!(
            "Java could not be started ({}): {error}",
            jdk.java().display()
        )
    })?;
    if let Some(stdout) = child.stdout.take() {
        pump(stdout, "stdout", tx.clone());
    }
    if let Some(stderr) = child.stderr.take() {
        pump(stderr, "stderr", tx.clone());
    }
    Ok(Process { child })
}

impl Process {
    /// Ends the program, if it is still running.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }

    /// Whether the program has ended already.
    pub fn has_ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// The exit code, once the program has ended: waits a moment for it to.
    pub fn exit_code(&mut self) -> Option<i32> {
        for _ in 0..40 {
            if let Ok(Some(status)) = self.child.try_wait() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        self.child.wait().ok().and_then(|status| status.code())
    }
}

/// Reads what the program prints, until it ends, and passes it on as output.
fn pump(mut stream: impl Read + Send + 'static, category: &'static str, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        let mut pending = Vec::new();
        loop {
            let read = match stream.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            pending.extend_from_slice(&buffer[..read]);
            let text = take_text(&mut pending);
            if !text.is_empty() && tx.send(Msg::Output(category, text)).is_err() {
                return;
            }
        }
        if !pending.is_empty() {
            let _ = tx.send(Msg::Output(
                category,
                String::from_utf8_lossy(&pending).into_owned(),
            ));
        }
        let _ = tx.send(Msg::PumpDone);
    });
}

/// The text at the start of `bytes`, which is removed; a character cut in two by the end of
/// what was read stays for the next read.
pub fn take_text(bytes: &mut Vec<u8>) -> String {
    let valid = match std::str::from_utf8(bytes) {
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        // Bytes that are no UTF-8 at all are shown as they come.
        _ => bytes.len(),
    };
    let text = String::from_utf8_lossy(&bytes[..valid]).into_owned();
    bytes.drain(..valid);
    text
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_launch_request_is_read_with_the_names_the_editor_uses() {
        let settings = Settings::read(&json!({
            "mainClass": "app.Main",
            "classPaths": ["out", "lib/a.jar"],
            "vmArgs": "-Xmx1g -Dname=\"two words\"",
            "args": ["-v", "x"],
            "cwd": "C:/work",
            "env": {"A": "1"},
            "sourcePaths": ["src"],
            "stopOnEntry": true
        }))
        .expect("settings");
        assert_eq!(settings.main_class, "app.Main");
        assert_eq!(settings.class_path, ["out", "lib/a.jar"]);
        assert_eq!(settings.vm_args, ["-Xmx1g", "-Dname=two words"]);
        assert_eq!(settings.env["A"], "1");
        assert!(settings.stop_on_entry);
        assert_eq!(settings.console, "internalConsole");
        assert!(Settings::read(&json!({"args": []})).is_err());
    }

    #[test]
    fn the_command_line_has_the_agent_the_options_the_class_path_and_the_class() {
        let settings = Settings {
            main_class: "Main".to_owned(),
            class_path: vec!["out".to_owned()],
            vm_args: vec!["-Xmx1g".to_owned()],
            args: vec!["go".to_owned()],
            ..Settings::default()
        };
        let words = settings.command_line(&Settings::agent("127.0.0.1:0"), None);
        assert!(words[0].starts_with("-agentlib:jdwp=transport=dt_socket,server=n,suspend=y"));
        let tail: Vec<&str> = words.iter().skip(4).map(String::as_str).collect();
        assert_eq!(tail, ["-Xmx1g", "-cp", "out", "Main", "go"]);
        let with_file = settings.command_line("-agentlib:x", Some(Path::new("cp.args")));
        assert!(with_file.contains(&"@cp.args".to_owned()));
        assert!(!with_file.contains(&"-cp".to_owned()));
        assert!(settings.class_path_file().starts_with("-cp \"out"));
    }

    #[test]
    fn the_file_of_the_class_path_is_new_each_time_and_removed_with_its_handle() {
        let first = write_argfile("-cp \"a\"\n").expect("a file");
        let second = write_argfile("-cp \"b\"\n").expect("a file");
        assert_ne!(first.to_path_buf(), second.to_path_buf());
        assert_eq!(
            std::fs::read_to_string(&first).expect("its text"),
            "-cp \"a\"\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&first)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0, "only its owner reads it");
        }
        let path = first.to_path_buf();
        drop(first);
        assert!(!path.exists());
    }

    #[test]
    fn a_character_cut_by_a_read_waits_for_the_rest() {
        let mut bytes = "ab".as_bytes().to_vec();
        bytes.push(0xC3);
        assert_eq!(take_text(&mut bytes), "ab");
        assert_eq!(bytes, [0xC3]);
        bytes.push(0xB1);
        assert_eq!(take_text(&mut bytes), "ñ");
        assert_eq!(bytes, Vec::<u8>::new());
    }

    #[test]
    fn words_are_split_the_way_a_shell_splits_them() {
        assert_eq!(split_words("a  b"), ["a", "b"]);
        assert_eq!(split_words("a \"b c\" ''"), ["a", "b c", ""]);
        assert_eq!(split_words("   "), Vec::<String>::new());
    }
}
