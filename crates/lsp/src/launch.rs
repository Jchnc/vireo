//! Starting a language server: where its process runs and how its streams
//! reach the client.
//!
//! The client speaks the protocol over any pair of byte streams, so a server
//! may run on this machine or, started by another [`Launcher`], on another
//! one. What differs between them is gathered here.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use crate::uri::UriMap;
use crate::{LspError, ServerConfig};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The process of a server, as far as the client cares: whether it ended,
/// and a way to end it.
pub trait ServerProcess: Send {
    /// How the process ended: `Some` once it has, with its exit code when it
    /// had one; `None` while it runs.
    fn try_exit(&mut self) -> Option<Option<i32>>;

    /// Ends the process, at once if it can be, and does not wait for it.
    fn kill(&mut self);

    /// Waits for the process to end and returns its exit code, when it had
    /// one.
    fn wait(&mut self) -> Option<i32>;
}

/// A server that was started: its streams and its process.
pub struct Launched {
    /// What the server writes to its standard output.
    pub reader: Box<dyn Read + Send>,
    /// What the server reads from its standard input.
    pub writer: Box<dyn Write + Send>,
    /// What the server writes to its standard error, which is kept for the
    /// message that says why it stopped.
    pub stderr: Box<dyn Read + Send>,
    /// The process, which is ended when the client is done with the server.
    pub process: Box<dyn ServerProcess>,
    /// How the URIs of the files differ between here and where the server
    /// runs; `None` when they are the same.
    pub uri_map: Option<UriMap>,
    /// Whether the server runs on this machine, where it can be told the id
    /// of this process and exit when it is gone.
    pub local: bool,
}

/// Starts server processes.
pub trait Launcher: Send + Sync {
    /// Starts the server `config` describes, in the folder `root`, with the variables of `env`
    /// set in its environment on top of the ones it would have had.
    ///
    /// # Errors
    /// Fails when the server cannot be found or started.
    fn launch(
        &self,
        config: &ServerConfig,
        root: &Path,
        env: &[(String, String)],
    ) -> Result<Launched, LspError>;
}

/// Runs servers as processes of this machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct LocalLauncher;

impl Launcher for LocalLauncher {
    fn launch(
        &self,
        config: &ServerConfig,
        root: &Path,
        env: &[(String, String)],
    ) -> Result<Launched, LspError> {
        let program = which::which(&config.command)
            .map_err(|_| LspError::NotFound(config.command.display().to_string()))?;
        let mut command = Command::new(program);
        command.args(&config.args);
        // Set before the caller's variables, which may say otherwise. A server runs in the folder
        // it serves, and `cmd.exe`, which runs the `.cmd` shim of an npm server, looks for the
        // programs the shim names in that folder before the `PATH`: a `node.exe` of the folder
        // would run in place of Node.
        #[cfg(windows)]
        command.env("NoDefaultCurrentDirectoryInExePath", "1");
        command
            .envs(env.iter().map(|(name, value)| (name, value)))
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // A GUI app must not flash a console for every server it starts.
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| LspError::Spawn(format!("{}: {error}", config.command.display())))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            kill_child(&mut child);
            return Err(LspError::Spawn("missing standard streams".to_owned()));
        };
        Ok(Launched {
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            stderr: Box::new(stderr),
            process: Box::new(Local(child)),
            uri_map: None,
            local: true,
        })
    }
}

/// A server process of this machine.
struct Local(Child);

impl ServerProcess for Local {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        match self.0.try_wait() {
            Ok(Some(status)) => Some(status.code()),
            Ok(None) => None,
            // A process that cannot be asked is as good as ended.
            Err(_) => Some(None),
        }
    }

    fn kill(&mut self) {
        kill_child(&mut self.0);
    }

    fn wait(&mut self) -> Option<i32> {
        self.0.wait().ok().and_then(|status| status.code())
    }
}

fn kill_child(child: &mut Child) {
    if !matches!(child.try_wait(), Ok(None)) {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // npm shims run the real server as a grandchild that `kill` alone leaves behind.
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_starts_with_the_variables_it_is_given() {
        let (command, args) = if cfg!(windows) {
            ("cmd", ["/C", "echo %VIREO_PIN%"])
        } else {
            ("sh", ["-c", "echo $VIREO_PIN"])
        };
        let config = ServerConfig {
            name: "echo".to_owned(),
            command: command.into(),
            args: args.map(str::to_owned).to_vec(),
            language_ids: Vec::new(),
        };
        let env = [("VIREO_PIN".to_owned(), "pinned".to_owned())];
        let mut launched = LocalLauncher
            .launch(&config, &std::env::temp_dir(), &env)
            .expect("started");
        let mut printed = String::new();
        launched.reader.read_to_string(&mut printed).expect("read");
        assert_eq!(printed.trim(), "pinned");
        launched.process.wait();
    }

    #[cfg(windows)]
    #[test]
    fn a_server_does_not_run_programs_of_the_folder_it_serves() {
        let config = ServerConfig {
            name: "echo".to_owned(),
            command: "cmd".into(),
            args: ["/C", "echo %NoDefaultCurrentDirectoryInExePath%"]
                .map(str::to_owned)
                .to_vec(),
            language_ids: Vec::new(),
        };
        let mut launched = LocalLauncher
            .launch(&config, &std::env::temp_dir(), &[])
            .expect("started");
        let mut printed = String::new();
        launched.reader.read_to_string(&mut printed).expect("read");
        assert_eq!(printed.trim(), "1");
        launched.process.wait();
    }
}
