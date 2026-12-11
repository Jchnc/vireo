//! An in-process SSH server with an SFTP subsystem over a temporary
//! directory, and prompts that answer from a script. Loopback only.

// The server handlers mirror the trait's `async fn` signatures.
#![allow(clippy::unused_async_trait_impl)]

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use futures::FutureExt;
use futures::executor::block_on;
use futures::future::BoxFuture;
use russh::keys::known_hosts::learn_known_hosts_path;
use russh::keys::ssh_key::{Algorithm, LineEnding, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg, Response, VerifiedPublicKey};
use russh::{Channel, ChannelId, MethodKind, MethodSet};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, SftpString,
    Status, StatusCode, Version,
};
use tempfile::TempDir;

use crate::agent::AgentConfig;
use crate::config::HostConfig;
use crate::credentials::CredentialStore;
use crate::error::RemoteError;
use crate::exec::{CommandRunner, ExecEvent, ExecStream};
use crate::prompts::{PasswordAnswer, Prompts};
use crate::runtime;
use crate::session::{ConnectOptions, Session};
use zeroize::Zeroizing;

/// Held by a test while it sets which folders git treats as restricted, since that setting is
/// one for the whole process and tests run side by side.
pub(crate) static TRUST: Mutex<()> = Mutex::new(());

/// The only account the server knows.
pub(crate) const USER: &str = "tester";

/// What the server reports as the user's home directory.
pub(crate) const HOME: &str = "/home/tester";

/// How the server behaves.
#[derive(Clone, Default)]
pub(crate) struct ServerOptions {
    pub client_keys: Vec<PublicKey>,
    pub password: Option<String>,
    pub keyboard_interactive: bool,
    /// Limits the advertised authentication methods.
    pub methods: Option<Vec<MethodKind>>,
    /// Behave like an SFTP server without `posix-rename@openssh.com`, whose
    /// plain rename refuses to replace an existing file.
    pub no_posix_rename: bool,
    /// Host keys the server holds; one fresh Ed25519 key when empty.
    pub host_keys: Vec<PrivateKey>,
    /// Run `sh -c ...` commands for real, with the server's remote `/` being
    /// the sandbox directory. Needs a POSIX shell on the machine the tests
    /// run on.
    pub run_shell: bool,
    /// Serve this folder as the host's `/` instead of an empty temporary one, which is for
    /// trying the server by hand (see `qa_server`).
    pub sandbox: Option<PathBuf>,
    /// Listen on this port instead of any free one; 0 for any.
    pub port: u16,
}

pub(crate) struct ServerState {
    options: ServerOptions,
    sandbox: PathBuf,
    pub auth_attempts: AtomicUsize,
    pub password_attempts: AtomicUsize,
    pub rename_refusals: AtomicUsize,
    pub sftp_opened: AtomicUsize,
    /// Destinations the server was asked to forward to, as `host:port`.
    pub forwarded: Mutex<Vec<String>>,
    /// The window sizes pseudo-terminals were asked for, then resized to,
    /// as `(columns, rows)`.
    pub window_sizes: Mutex<Vec<(u32, u32)>>,
    sftp_channels: Mutex<Vec<(server::Handle, ChannelId)>>,
}

pub(crate) struct TestServer {
    pub port: u16,
    pub state: Arc<ServerState>,
    pub host_key: PublicKey,
    /// Where the host's `/` is on the real disk.
    sandbox: PathBuf,
    /// Keeps a temporary sandbox until the server is dropped.
    _temporary: Option<TempDir>,
    accept: tokio::task::JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

pub(crate) fn generate_key() -> PrivateKey {
    PrivateKey::random(&mut russh::keys::key::safe_rng(), Algorithm::Ed25519).unwrap()
}

impl TestServer {
    pub(crate) fn start(options: ServerOptions) -> Self {
        let temporary = options
            .sandbox
            .is_none()
            .then(|| tempfile::tempdir().unwrap());
        let sandbox = options
            .sandbox
            .clone()
            .or_else(|| temporary.as_ref().map(|dir| dir.path().to_path_buf()))
            .unwrap();
        std::fs::create_dir_all(sandbox.join("home").join(USER)).unwrap();

        let host_keys = if options.host_keys.is_empty() {
            vec![generate_key()]
        } else {
            options.host_keys.clone()
        };
        let host_key = host_keys[0].public_key().clone();
        let methods = options
            .methods
            .as_deref()
            .map_or_else(MethodSet::server_supported, MethodSet::from);
        let config = Arc::new(server::Config {
            keys: host_keys,
            methods,
            // The default delays every rejected attempt by a second.
            auth_rejection_time: Duration::from_millis(2),
            auth_rejection_time_initial: Some(Duration::ZERO),
            inactivity_timeout: Some(Duration::from_secs(60)),
            ..server::Config::default()
        });

        let listener = std::net::TcpListener::bind(("127.0.0.1", options.port)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();

        let state = Arc::new(ServerState {
            options,
            sandbox: sandbox.clone(),
            auth_attempts: AtomicUsize::new(0),
            password_attempts: AtomicUsize::new(0),
            rename_refusals: AtomicUsize::new(0),
            sftp_opened: AtomicUsize::new(0),
            forwarded: Mutex::new(Vec::new()),
            window_sizes: Mutex::new(Vec::new()),
            sftp_channels: Mutex::new(Vec::new()),
        });

        let accept_state = Arc::clone(&state);
        let accept = runtime::runtime().unwrap().spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            while let Ok((stream, _)) = listener.accept().await {
                let handler = SshHandler {
                    state: Arc::clone(&accept_state),
                    channels: HashMap::new(),
                    programs: HashMap::new(),
                };
                let config = Arc::clone(&config);
                tokio::spawn(async move {
                    if let Ok(running) = server::run_stream(config, stream, handler).await {
                        let _ = running.await;
                    }
                });
            }
        });

        Self {
            port,
            state,
            host_key,
            sandbox,
            _temporary: temporary,
            accept,
        }
    }

    /// Where a remote path lives on the real disk.
    pub(crate) fn on_disk(&self, remote: &str) -> PathBuf {
        local_path(&self.sandbox, remote)
    }

    pub(crate) fn host(&self, alias: &str, identity_files: Vec<PathBuf>) -> HostConfig {
        HostConfig {
            alias: alias.to_owned(),
            host_name: "127.0.0.1".to_owned(),
            port: self.port,
            user: USER.to_owned(),
            identity_files,
            proxy: None,
        }
    }

    pub(crate) fn account(&self) -> String {
        format!("{USER}@127.0.0.1:{}", self.port)
    }

    /// Records the server's key in `known_hosts`, as if the user had accepted it.
    pub(crate) fn trust(&self, known_hosts: &Path) {
        learn_known_hosts_path("127.0.0.1", self.port, &self.host_key, known_hosts).unwrap();
    }

    /// Closes every SFTP channel while leaving the SSH connection up.
    pub(crate) fn kill_sftp_channels(&self) {
        let channels: Vec<_> = self.state.sftp_channels.lock().unwrap().drain(..).collect();
        for (handle, channel) in channels {
            block_on(runtime::spawn(async move {
                let _ = handle.close(channel).await;
            }))
            .unwrap();
        }
    }
}

fn local_path(sandbox: &Path, remote: &str) -> PathBuf {
    let mut path = sandbox.to_path_buf();
    path.extend(
        remote
            .split('/')
            .filter(|part| !part.is_empty() && *part != "."),
    );
    path
}

/// A command with the absolute directories it enters (`cd /x`, as the
/// search and watch scripts do) moved into the sandbox.
fn in_sandbox(command: &str, sandbox: &Path) -> String {
    let root = sandbox.to_string_lossy().replace('\\', "/");
    command
        .replace("cd /", &format!("cd {root}/"))
        .replace("cd '/", &format!("cd '{root}/"))
}

/// Resolves `.` and `..` and anchors relative paths at the home directory.
fn normalize(remote: &str) -> String {
    let joined = if remote.starts_with('/') {
        remote.to_owned()
    } else {
        format!("{HOME}/{remote}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

struct SshHandler {
    state: Arc<ServerState>,
    channels: HashMap<ChannelId, Channel<Msg>>,
    /// The programs running for channels, which are written to and killed.
    programs: HashMap<ChannelId, Program>,
}

/// A program the server runs for a channel.
struct Program {
    /// What the client sent; `None` once it ended its input.
    stdin: Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>,
    /// Dropped with the program, which ends it.
    _kill: tokio::sync::oneshot::Sender<()>,
}

const KBDINT_PROMPTS: &[(Cow<'static, str>, bool)] = &[(Cow::Borrowed("Password: "), false)];

impl server::Handler for SshHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.state.auth_attempts.fetch_add(1, Ordering::SeqCst);
        self.state.password_attempts.fetch_add(1, Ordering::SeqCst);
        let right = user == USER && self.state.options.password.as_deref() == Some(password);
        Ok(if right { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_publickey(
        &mut self,
        user: &str,
        key: VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        self.state.auth_attempts.fetch_add(1, Ordering::SeqCst);
        let known = self
            .state
            .options
            .client_keys
            .iter()
            .any(|allowed| allowed.key_data() == key.public_key.key_data());
        Ok(if user == USER && known {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        if !self.state.options.keyboard_interactive {
            return Ok(Auth::reject());
        }
        let Some(mut answers) = response else {
            return Ok(Auth::Partial {
                name: Cow::Borrowed(""),
                instructions: Cow::Borrowed(""),
                prompts: Cow::Borrowed(KBDINT_PROMPTS),
            });
        };
        self.state.auth_attempts.fetch_add(1, Ordering::SeqCst);
        self.state.password_attempts.fetch_add(1, Ordering::SeqCst);
        let given = answers.next();
        let right = user == USER
            && given.is_some_and(|given| {
                self.state.options.password.as_deref().map(str::as_bytes) == Some(&given[..])
            });
        Ok(if right { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    /// Forwards the channel to the TCP address it names, like an OpenSSH
    /// server with `AllowTcpForwarding` on.
    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host_to_connect: &str,
        port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: server::ChannelOpenHandle,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.state
            .forwarded
            .lock()
            .unwrap()
            .push(format!("{host_to_connect}:{port_to_connect}"));
        let Ok(port) = u16::try_from(port_to_connect) else {
            return Ok(());
        };
        let Ok(target) = tokio::net::TcpStream::connect((host_to_connect, port)).await else {
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let mut target = target;
            let mut channel = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut channel, &mut target).await;
        });
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        let channel = self.channels.remove(&channel_id);
        match (name, channel) {
            ("sftp", Some(channel)) => {
                session.channel_success(channel_id)?;
                self.state.sftp_opened.fetch_add(1, Ordering::SeqCst);
                self.state
                    .sftp_channels
                    .lock()
                    .unwrap()
                    .push((session.handle(), channel_id));
                let sftp = SftpServer {
                    state: Arc::clone(&self.state),
                    handles: HashMap::new(),
                    next_handle: 0,
                };
                russh_sftp::server::run(channel.into_stream(), sftp).await;
            }
            _ => session.channel_failure(channel_id)?,
        }
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if let Some(stdin) = self
            .programs
            .get(&channel)
            .and_then(|program| program.stdin.as_ref())
        {
            let _ = stdin.send(data.to_vec());
        }
        Ok(())
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if let Some(program) = self.programs.get_mut(&channel) {
            program.stdin = None;
        }
        Ok(())
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.programs.remove(&channel);
        Ok(())
    }

    /// Accepts a pseudo-terminal and notes its size. The commands the server
    /// runs get no terminal: echo, line editing and signals are not
    /// emulated.
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.state
            .window_sizes
            .lock()
            .unwrap()
            .push((col_width, row_height));
        session.channel_success(channel)
    }

    async fn window_change_request(
        &mut self,
        _channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.state
            .window_sizes
            .lock()
            .unwrap()
            .push((col_width, row_height));
        Ok(())
    }

    /// Starts `sh` reading the commands the client sends, when the server
    /// runs commands for real.
    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if !self.state.options.run_shell {
            return session.channel_failure(channel);
        }
        session.channel_success(channel)?;
        let mut shell = std::process::Command::new("sh");
        without_repository_variables(&mut shell);
        self.start(shell, channel, session);
        Ok(())
    }

    /// Understands `echo <text>`, `fail`, `flood` and `trickle`, and
    /// `sh -c` when the server runs commands for real; nothing else runs.
    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(data).into_owned();
        session.channel_success(channel)?;
        let status = if let Some(text) = command.strip_prefix("echo ") {
            session.data(channel, format!("{text}\n").into_bytes())?;
            0
        } else if command == "fail" {
            session.extended_data(channel, 1, b"boom\n".to_vec())?;
            7
        } else if command.starts_with("sh -c ") && self.state.options.run_shell {
            let command = in_sandbox(&command, &self.state.sandbox);
            self.start(shell(&command), channel, session);
            return Ok(());
        } else if command == "trickle" {
            // Output that arrives over time, which a search or a watcher
            // reads while the command still runs. The session only sends
            // what a handler queued once it returns, so a task sends it.
            let handle = session.handle();
            tokio::spawn(async move {
                for part in ["one\n", "two\n", "three\n"] {
                    let _ = handle.data(channel, part.as_bytes().to_vec()).await;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                let _ = handle.exit_status_request(channel, 0).await;
                let _ = handle.eof(channel).await;
                let _ = handle.close(channel).await;
            });
            return Ok(());
        } else if command == "flood" {
            for _ in 0..8 {
                session.data(channel, vec![b'x'; 16 * 1024])?;
            }
            0
        } else {
            session.extended_data(channel, 1, b"unknown command\n".to_vec())?;
            127
        };
        session.exit_status_request(channel, status)?;
        session.eof(channel)?;
        session.close(channel)?;
        Ok(())
    }
}

impl SshHandler {
    /// Starts `process` for `channel`: what the client sends goes to its
    /// input, what it prints to the client, and the channel ends with it.
    fn start(
        &mut self,
        process: std::process::Command,
        channel: ChannelId,
        session: &mut server::Session,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let handle = session.handle();
        let mut process = tokio::process::Command::from(process);
        process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let (input, mut typed) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let (kill, killed) = tokio::sync::oneshot::channel::<()>();
        self.programs.insert(
            channel,
            Program {
                stdin: Some(input),
                _kill: kill,
            },
        );
        tokio::spawn(async move {
            let Ok(mut child) = process.spawn() else {
                let _ = handle
                    .extended_data(channel, 1, b"cannot run sh\n".to_vec())
                    .await;
                let _ = handle.exit_status_request(channel, 127).await;
                let _ = handle.eof(channel).await;
                let _ = handle.close(channel).await;
                return;
            };
            let (Some(mut stdin), Some(mut stdout), Some(mut stderr)) =
                (child.stdin.take(), child.stdout.take(), child.stderr.take())
            else {
                return;
            };
            // Dropping the input once the client ended its own is what a
            // closed pipe looks like to the program.
            tokio::spawn(async move {
                while let Some(bytes) = typed.recv().await {
                    if stdin.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
            });
            let output = {
                let handle = handle.clone();
                async move {
                    let mut buffer = vec![0; 16 * 1024];
                    while let Ok(read) = stdout.read(&mut buffer).await {
                        if read == 0 || handle.data(channel, buffer[..read].to_vec()).await.is_err()
                        {
                            break;
                        }
                    }
                }
            };
            let errors = {
                let handle = handle.clone();
                async move {
                    let mut buffer = vec![0; 16 * 1024];
                    while let Ok(read) = stderr.read(&mut buffer).await {
                        if read == 0
                            || handle
                                .extended_data(channel, 1, buffer[..read].to_vec())
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                }
            };
            let finished = async {
                tokio::join!(output, errors);
                child.wait().await
            };
            let status = tokio::select! {
                status = finished => status.ok().and_then(|status| status.code()),
                // The client closed the channel, or the connection is gone.
                _ = killed => None,
            };
            let code = u32::try_from(status.unwrap_or(-1)).unwrap_or(255);
            let _ = handle.exit_status_request(channel, code).await;
            let _ = handle.eof(channel).await;
            let _ = handle.close(channel).await;
        });
    }
}

enum Opened {
    File(std::fs::File),
    Dir(VecDeque<File>),
}

struct SftpServer {
    state: Arc<ServerState>,
    handles: HashMap<String, Opened>,
    next_handle: u64,
}

fn code(error: &io::Error) -> StatusCode {
    match error.kind() {
        // OpenSSH answers a path under a file, as it does a missing one, with "no such file".
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => StatusCode::NoSuchFile,
        io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".to_owned(),
        language_tag: "en-US".to_owned(),
    }
}

fn key_of(handle: &SftpHandle) -> String {
    String::from_utf8_lossy(handle.as_bytes()).into_owned()
}

fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(mode & 0o7777);
    }
    #[cfg(not(unix))]
    permissions.set_readonly(mode & 0o222 == 0);
    std::fs::set_permissions(path, permissions)
}

impl SftpServer {
    fn local(&self, remote: &str) -> PathBuf {
        local_path(&self.state.sandbox, &normalize(remote))
    }

    /// The server's path for `remote` with the symlinks followed, as `realpath` answers when the
    /// path exists, and only with the dots resolved when it does not.
    fn resolve(&self, remote: &str) -> String {
        let real = std::fs::canonicalize(self.local(remote)).ok();
        let root = std::fs::canonicalize(&self.state.sandbox).ok();
        let inside = real
            .as_deref()
            .zip(root.as_deref())
            .and_then(|(real, root)| real.strip_prefix(root).ok());
        match inside {
            Some(inside) => {
                let parts: Vec<_> = inside
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy())
                    .collect();
                format!("/{}", parts.join("/"))
            }
            None => normalize(remote),
        }
    }

    fn register(&mut self, opened: Opened) -> SftpHandle {
        self.next_handle += 1;
        let key = format!("h{}", self.next_handle);
        self.handles.insert(key.clone(), opened);
        key.into()
    }

    fn file(&mut self, handle: &SftpHandle) -> Result<&mut std::fs::File, StatusCode> {
        match self.handles.get_mut(&key_of(handle)) {
            Some(Opened::File(file)) => Ok(file),
            _ => Err(StatusCode::Failure),
        }
    }
}

impl russh_sftp::server::Handler for SftpServer {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        let mut version = Version::new();
        if !self.state.options.no_posix_rename {
            version
                .extensions
                .insert("posix-rename@openssh.com".to_owned(), "1".to_owned());
        }
        Ok(version)
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        pflags: OpenFlags,
        attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.local(&filename);
        let options: std::fs::OpenOptions = pflags.into();
        let file = options.open(&path).map_err(|e| code(&e))?;
        if let (true, Some(mode)) = (pflags.contains(OpenFlags::EXCLUDE), attrs.permissions) {
            set_mode(&path, mode).map_err(|e| code(&e))?;
        }
        Ok(Handle {
            id,
            handle: self.register(Opened::File(file)),
        })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.handles.remove(&key_of(&handle));
        Ok(ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let file = self.file(&handle)?;
        file.seek(SeekFrom::Start(offset)).map_err(|e| code(&e))?;
        let mut buffer = vec![0; len as usize];
        let read = file.read(&mut buffer).map_err(|e| code(&e))?;
        if read == 0 {
            return Err(StatusCode::Eof);
        }
        buffer.truncate(read);
        Ok(Data { id, data: buffer })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let file = self.file(&handle)?;
        file.seek(SeekFrom::Start(offset)).map_err(|e| code(&e))?;
        file.write_all(&data).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let metadata = std::fs::symlink_metadata(self.local(&path)).map_err(|e| code(&e))?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&metadata),
        })
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let metadata = std::fs::metadata(self.local(&path)).map_err(|e| code(&e))?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&metadata),
        })
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: SftpString,
        attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        if let Some(mode) = attrs.permissions {
            set_mode(&self.local(&path), mode).map_err(|e| code(&e))?;
        }
        Ok(ok(id))
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        let directory = self.local(&path);
        let mut files = VecDeque::new();
        // Real servers list these; the client has to drop them.
        for name in [".", ".."] {
            let metadata = std::fs::metadata(&directory).map_err(|e| code(&e))?;
            files.push_back(File::new(name, FileAttributes::from(&metadata)));
        }
        for entry in std::fs::read_dir(&directory).map_err(|e| code(&e))? {
            let entry = entry.map_err(|e| code(&e))?;
            let metadata = std::fs::symlink_metadata(entry.path()).map_err(|e| code(&e))?;
            files.push_back(File::new(
                entry.file_name().to_string_lossy(),
                FileAttributes::from(&metadata),
            ));
        }
        Ok(Handle {
            id,
            handle: self.register(Opened::Dir(files)),
        })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let Some(Opened::Dir(files)) = self.handles.get_mut(&key_of(&handle)) else {
            return Err(StatusCode::Failure);
        };
        if files.is_empty() {
            return Err(StatusCode::Eof);
        }
        // Small batches make the client loop.
        let batch: Vec<File> = files.drain(..files.len().min(3)).collect();
        Ok(Name { id, files: batch })
    }

    async fn remove(&mut self, id: u32, filename: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.local(&filename)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: SftpString,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.local(&path)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.local(&path)).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        Ok(Name {
            id,
            files: vec![File::dummy(self.resolve(&path))],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: SftpString,
        newpath: SftpString,
    ) -> Result<Status, Self::Error> {
        let target = self.local(&newpath);
        // SFTP v3 renames never replace an existing target.
        if target.exists() {
            self.state.rename_refusals.fetch_add(1, Ordering::SeqCst);
            return Err(StatusCode::Failure);
        }
        std::fs::rename(self.local(&oldpath), target).map_err(|e| code(&e))?;
        Ok(ok(id))
    }

    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, Self::Error> {
        if request != "posix-rename@openssh.com" || self.state.options.no_posix_rename {
            return Err(StatusCode::OpUnsupported);
        }
        let mut rest = data.as_slice();
        let mut take = || -> Option<String> {
            let (length, tail) = rest.split_first_chunk::<4>()?;
            let length = u32::from_be_bytes(*length) as usize;
            let (text, tail) = tail.split_at_checked(length)?;
            rest = tail;
            Some(String::from_utf8_lossy(text).into_owned())
        };
        let (Some(from), Some(to)) = (take(), take()) else {
            return Err(StatusCode::BadMessage);
        };
        std::fs::rename(self.local(&from), self.local(&to)).map_err(|e| code(&e))?;
        Ok(Packet::Status(ok(id)))
    }
}

/// Prompts answered from a script. An empty script cancels, and every call
/// is counted so tests can prove a prompt did not happen.
#[derive(Default)]
pub(crate) struct ScriptedPrompts {
    trust_unknown_hosts: AtomicBool,
    passphrases: Mutex<VecDeque<Option<Zeroizing<String>>>>,
    passwords: Mutex<VecDeque<Option<PasswordAnswer>>>,
    pub host_key_calls: Mutex<Vec<HostKeyCall>>,
    pub passphrase_calls: AtomicUsize,
    pub password_calls: AtomicUsize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostKeyCall {
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    pub changed: bool,
}

impl ScriptedPrompts {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Prompts that accept any unknown host key.
    pub(crate) fn trusting() -> Arc<Self> {
        let prompts = Self::default();
        prompts.trust_unknown_hosts.store(true, Ordering::SeqCst);
        Arc::new(prompts)
    }

    pub(crate) fn expect_passphrases(&self, answers: &[Option<&str>]) {
        self.passphrases.lock().unwrap().extend(
            answers
                .iter()
                .map(|a| a.map(|text| Zeroizing::new(text.to_owned()))),
        );
    }

    pub(crate) fn expect_passwords(&self, answers: &[Option<(&str, bool)>]) {
        self.passwords
            .lock()
            .unwrap()
            .extend(answers.iter().map(|answer| {
                answer.map(|(password, remember)| PasswordAnswer {
                    password: Zeroizing::new(password.to_owned()),
                    remember,
                })
            }));
    }

    pub(crate) fn host_key_calls(&self) -> Vec<HostKeyCall> {
        self.host_key_calls.lock().unwrap().clone()
    }

    pub(crate) fn passphrase_calls(&self) -> usize {
        self.passphrase_calls.load(Ordering::SeqCst)
    }

    pub(crate) fn password_calls(&self) -> usize {
        self.password_calls.load(Ordering::SeqCst)
    }
}

impl Prompts for ScriptedPrompts {
    fn confirm_host_key(
        &self,
        host: &str,
        port: u16,
        algorithm: &str,
        fingerprint_sha256: &str,
        changed: bool,
    ) -> BoxFuture<'static, bool> {
        self.host_key_calls.lock().unwrap().push(HostKeyCall {
            host: host.to_owned(),
            port,
            algorithm: algorithm.to_owned(),
            fingerprint: fingerprint_sha256.to_owned(),
            changed,
        });
        let answer = self.trust_unknown_hosts.load(Ordering::SeqCst);
        async move { answer }.boxed()
    }

    fn passphrase(&self, _key_path: &Path) -> BoxFuture<'static, Option<Zeroizing<String>>> {
        self.passphrase_calls.fetch_add(1, Ordering::SeqCst);
        let answer = self.passphrases.lock().unwrap().pop_front().flatten();
        async move { answer }.boxed()
    }

    fn password(&self, _user: &str, _host: &str) -> BoxFuture<'static, Option<PasswordAnswer>> {
        self.password_calls.fetch_add(1, Ordering::SeqCst);
        let answer = self.passwords.lock().unwrap().pop_front().flatten();
        async move { answer }.boxed()
    }
}

/// Writes `key` in OpenSSH format, optionally protected by a passphrase.
pub(crate) fn write_key(
    directory: &Path,
    name: &str,
    key: &PrivateKey,
    passphrase: Option<&str>,
) -> PathBuf {
    let key = match passphrase {
        Some(passphrase) => key
            .encrypt(&mut russh::keys::key::safe_rng(), passphrase)
            .unwrap(),
        None => key.clone(),
    };
    let path = directory.join(name);
    std::fs::write(&path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    path
}

/// Options that keep a test away from the real `~/.ssh`, the OS keyring and
/// any running agent.
pub(crate) fn options(directory: &Path, store: Arc<dyn CredentialStore>) -> ConnectOptions {
    ConnectOptions {
        known_hosts: directory.join("known_hosts"),
        credentials: store,
        timeout: Duration::from_secs(10),
        keepalive: Duration::from_secs(30),
        agent: AgentConfig::Disabled,
        exec: true,
    }
}

/// Connects on the calling thread, which proves the futures need no
/// particular executor.
pub(crate) fn connect(
    host: HostConfig,
    prompts: &Arc<ScriptedPrompts>,
    options: ConnectOptions,
) -> Result<Session, RemoteError> {
    block_on(Session::connect(host, prompts.clone(), options))
}

/// A server that accepts one generated key, plus everything a test needs to
/// log in with it without a prompt.
pub(crate) struct KeyLogin {
    pub server: TestServer,
    /// Holds the key file and `known_hosts` for the test's lifetime.
    pub directory: TempDir,
    pub host: HostConfig,
    pub options: ConnectOptions,
    /// The public half of the key `host` logs in with.
    pub client_key: PublicKey,
}

impl KeyLogin {
    pub(crate) fn new() -> Self {
        Self::with(ServerOptions::default())
    }

    pub(crate) fn with(mut server_options: ServerOptions) -> Self {
        let key = generate_key();
        server_options.client_keys.push(key.public_key().clone());
        let server = TestServer::start(server_options);
        let directory = tempfile::tempdir().unwrap();
        let key_path = write_key(directory.path(), "id_ed25519", &key, None);
        let options = options(directory.path(), Arc::new(crate::MemoryStore::new()));
        server.trust(&options.known_hosts);
        let host = server.host("testbox", vec![key_path]);
        Self {
            server,
            directory,
            host,
            options,
            client_key: key.public_key().clone(),
        }
    }

    pub(crate) fn connect(&self) -> Session {
        connect(
            self.host.clone(),
            &ScriptedPrompts::new(),
            self.options.clone(),
        )
        .unwrap()
    }
}

/// Runs commands with this machine's `sh`. It stands in for a host in
/// tests, which exercise real `grep` and `git` output without a network.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LocalShell;

impl LocalShell {
    /// Whether a POSIX shell can be started here.
    pub(crate) fn available() -> bool {
        shell("exit 0")
            .status()
            .is_ok_and(|status| status.success())
    }
}

/// `sh -c command` without the repository variables a git hook sets, which
/// would otherwise make every `git` the command runs act on the repository
/// being committed to instead of the folder the test made.
pub(crate) fn shell(command: &str) -> std::process::Command {
    let mut shell = std::process::Command::new("sh");
    shell.args(["-c", command]);
    without_repository_variables(&mut shell);
    shell
}

/// Makes `command` ignore the variables that would point `git` at another
/// repository, and the author a hook is told: a commit made by a test is the
/// one the repository's own configuration says.
pub(crate) fn without_repository_variables(command: &mut std::process::Command) {
    for variable in vireo_git::REDIRECTING_VARS {
        command.env_remove(variable);
    }
    for variable in [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_AUTHOR_DATE",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "GIT_COMMITTER_DATE",
    ] {
        command.env_remove(variable);
    }
}

impl CommandRunner for LocalShell {
    fn stream(&self, command: &str) -> ExecStream {
        let (sender, receiver) = mpsc::channel();
        let command = command.to_owned();
        thread::spawn(move || run_locally(&command, &sender));
        ExecStream::from_channel(receiver)
    }
}

fn run_locally(command: &str, sender: &Sender<ExecEvent>) {
    let spawned = shell(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let _ = sender.send(ExecEvent::Stderr(error.to_string().into_bytes()));
            let _ = sender.send(ExecEvent::Exit(None));
            return;
        }
    };
    let errors = child.stderr.take().map(|mut stderr| {
        let sender = sender.clone();
        thread::spawn(move || pump(&mut stderr, &sender, ExecEvent::Stderr))
    });
    if let Some(mut stdout) = child.stdout.take() {
        pump(&mut stdout, sender, ExecEvent::Stdout);
    }
    if let Some(errors) = errors {
        let _ = errors.join();
    }
    let status = child.wait().ok().and_then(|status| status.code());
    let _ = sender.send(ExecEvent::Exit(
        status.and_then(|code| u32::try_from(code).ok()),
    ));
}

fn pump(from: &mut impl Read, to: &Sender<ExecEvent>, wrap: fn(Vec<u8>) -> ExecEvent) {
    let mut buffer = vec![0; 16 * 1024];
    while let Ok(read) = from.read(&mut buffer) {
        if read == 0 || to.send(wrap(buffer[..read].to_vec())).is_err() {
            break;
        }
    }
}
