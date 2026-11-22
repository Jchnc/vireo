//! An in-process SSH server with an SFTP subsystem over a temporary
//! directory, and prompts that answer from a script. Loopback only.

// The server handlers mirror the trait's `async fn` signatures.
#![allow(clippy::unused_async_trait_impl)]

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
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
use crate::prompts::{PasswordAnswer, Prompts};
use crate::runtime;
use crate::session::{ConnectOptions, Session};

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
}

pub(crate) struct ServerState {
    options: ServerOptions,
    sandbox: PathBuf,
    pub auth_attempts: AtomicUsize,
    pub password_attempts: AtomicUsize,
    pub rename_refusals: AtomicUsize,
    pub sftp_opened: AtomicUsize,
    sftp_channels: Mutex<Vec<(server::Handle, ChannelId)>>,
}

pub(crate) struct TestServer {
    pub port: u16,
    pub state: Arc<ServerState>,
    pub host_key: PublicKey,
    sandbox: TempDir,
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
        let sandbox = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(sandbox.path().join("home").join(USER)).unwrap();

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

        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();

        let state = Arc::new(ServerState {
            options,
            sandbox: sandbox.path().to_path_buf(),
            auth_attempts: AtomicUsize::new(0),
            password_attempts: AtomicUsize::new(0),
            rename_refusals: AtomicUsize::new(0),
            sftp_opened: AtomicUsize::new(0),
            sftp_channels: Mutex::new(Vec::new()),
        });

        let accept_state = Arc::clone(&state);
        let accept = runtime::runtime().unwrap().spawn(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            while let Ok((stream, _)) = listener.accept().await {
                let handler = SshHandler {
                    state: Arc::clone(&accept_state),
                    channels: HashMap::new(),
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
            accept,
        }
    }

    /// Where a remote path lives on the real disk.
    pub(crate) fn on_disk(&self, remote: &str) -> PathBuf {
        local_path(self.sandbox.path(), remote)
    }

    pub(crate) fn host(&self, alias: &str, identity_files: Vec<PathBuf>) -> HostConfig {
        HostConfig {
            alias: alias.to_owned(),
            host_name: "127.0.0.1".to_owned(),
            port: self.port,
            user: USER.to_owned(),
            identity_files,
            proxy_jump: None,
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

    /// Understands `echo <text>`, `fail` and `flood`; nothing else runs.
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
        io::ErrorKind::NotFound => StatusCode::NoSuchFile,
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
            files: vec![File::dummy(normalize(&path))],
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
    passphrases: Mutex<VecDeque<Option<String>>>,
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
        self.passphrases
            .lock()
            .unwrap()
            .extend(answers.iter().map(|a| a.map(str::to_owned)));
    }

    pub(crate) fn expect_passwords(&self, answers: &[Option<(&str, bool)>]) {
        self.passwords
            .lock()
            .unwrap()
            .extend(answers.iter().map(|answer| {
                answer.map(|(password, remember)| PasswordAnswer {
                    password: password.to_owned(),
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

    fn passphrase(&self, _key_path: &Path) -> BoxFuture<'static, Option<String>> {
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
