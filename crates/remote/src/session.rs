//! An authenticated SSH connection.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use russh::keys::ssh_key::{HashAlg, PublicKey};
use russh::keys::{PublicKeyOrCertificate, check_known_hosts_path};
use russh::{ChannelMsg, Disconnect, client};
use russh_sftp::client::SftpSession;

use crate::agent::AgentConfig;
use crate::auth;
use crate::config::{Environment, HostConfig, Proxy};
use crate::credentials::{CredentialStore, KeyringStore};
use crate::error::RemoteError;
use crate::exec::{CommandRunner, ExecStream};
use crate::names;
use crate::prompts::Prompts;
use crate::runtime::{self, Task};
use crate::transport::{self, DynStream};

/// How long opening the SFTP subsystem may take.
const SFTP_OPEN_TIMEOUT: Duration = Duration::from_secs(15);

/// Longest wait for one SFTP reply. Reads and writes move 256 KiB at a time,
/// so this is generous even on slow links.
const SFTP_REQUEST_TIMEOUT_SECS: u64 = 30;

/// The most a command may print before [`Session::exec`] gives up.
pub const MAX_EXEC_OUTPUT: usize = 32 * 1024 * 1024;

/// Settings of one connection attempt.
#[derive(Clone)]
pub struct ConnectOptions {
    /// The `known_hosts` file to check and extend. Default `~/.ssh/known_hosts`.
    pub known_hosts: PathBuf,
    /// Where saved passwords live. Default: the OS keyring.
    pub credentials: Arc<dyn CredentialStore>,
    /// Limit for the TCP connection plus the SSH handshake. Prompts the user
    /// answers do not count. Default 15 s.
    pub timeout: Duration,
    /// Interval of keepalive messages that detect dead links. Default 30 s.
    pub keepalive: Duration,
    /// Which SSH agent to use. Default: the system's.
    pub agent: AgentConfig,
    /// Whether programs may be run on the host. Without it the session only
    /// transfers files: every command, shell and terminal is refused with
    /// [`RemoteError::ExecDisabled`], which is what an SFTP-only account or
    /// a connection saved as file access wants. Default `true`.
    pub exec: bool,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            known_hosts: Environment::current().ssh_dir().join("known_hosts"),
            credentials: Arc::new(KeyringStore),
            timeout: Duration::from_secs(15),
            keepalive: Duration::from_secs(30),
            agent: AgentConfig::default(),
            exec: true,
        }
    }
}

impl std::fmt::Debug for ConnectOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectOptions")
            .field("known_hosts", &self.known_hosts)
            .field("timeout", &self.timeout)
            .field("keepalive", &self.keepalive)
            .field("agent", &self.agent)
            .field("exec", &self.exec)
            .finish_non_exhaustive()
    }
}

/// What a remote command produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    /// The exit code, or `None` when the process was killed by a signal or
    /// the server did not report one.
    pub status: Option<u32>,
    /// Everything written to standard output.
    pub stdout: Vec<u8>,
    /// Everything written to standard error.
    pub stderr: Vec<u8>,
}

/// Remembers the server's key during the handshake. It is judged only after
/// the handshake: nothing secret has been sent by then, and the user may take
/// as long as they like to decide without tripping the connect timeout.
pub(crate) struct ClientHandler {
    server_key: Arc<Mutex<Option<PublicKey>>>,
    /// Says that the connection is over when the handler is dropped, which is when its task
    /// ends, whether the other side hung up, the link broke or this side disconnected.
    _ended: Ended,
}

/// Tells whoever watches that the connection it belongs to has ended, once dropped.
struct Ended(tokio::sync::watch::Sender<bool>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        *self
            .server_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(server_public_key.public_key());
        std::future::ready(Ok(true))
    }
}

pub(crate) type Handle = client::Handle<ClientHandler>;

/// One connection to the host: what ends when the link does.
struct Inner {
    handle: Handle,
    /// The jump hosts the connection is forwarded through. They must stay
    /// open as long as `handle` is used.
    _jumps: Vec<Handle>,
    sftp: tokio::sync::Mutex<Option<Arc<SftpSession>>>,
    closed: AtomicBool,
    /// Turns true once the connection has ended.
    ended: tokio::sync::watch::Receiver<bool>,
    /// Whether commands may be run, see [`ConnectOptions::exec`].
    exec: bool,
}

/// What a [`Session`] and all its clones share.
struct Shared {
    /// The host the session was made for. Its alias names the virtual root the files of the host
    /// appear under, so it stays as it was when the connection is replaced.
    host: HostConfig,
    /// The connection in use, which [`Session::reattach`] replaces.
    current: RwLock<Arc<Inner>>,
}

/// A connected, authenticated SSH session. Cloning shares the session.
///
/// A session is a stable handle onto a connection that can be replaced: file systems, searches,
/// watchers and the like hold clones of it, so when the link is lost and made again
/// ([`reattach`](Self::reattach)) every one of them uses the new connection without being
/// told.
#[derive(Clone)]
pub struct Session {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("host", &self.shared.host.alias)
            .field("connected", &self.is_connected())
            .finish()
    }
}

impl CommandRunner for Session {
    fn stream(&self, command: &str) -> ExecStream {
        self.exec_stream(command)
    }

    fn allows_exec(&self) -> bool {
        self.allows_exec()
    }
}

pub(crate) async fn flatten<T>(task: Task<Result<T, RemoteError>>) -> Result<T, RemoteError> {
    task.await
        .unwrap_or_else(|_| Err(RemoteError::Ssh("ssh runtime stopped".to_owned())))
}

pub(crate) fn ssh_error(error: impl std::fmt::Display) -> RemoteError {
    RemoteError::Ssh(error.to_string())
}

impl Session {
    /// Connects and logs in, asking `prompts` whenever the user must decide
    /// or type something.
    ///
    /// Host keys are checked against `options.known_hosts`. An unknown host
    /// is shown to the user and, if accepted, appended to the file. A host
    /// whose key *differs* from the recorded one is never connected to:
    /// `prompts` is told so it can warn, and the result is
    /// [`RemoteError::HostKeyChanged`] whatever it answers. Fixing a changed
    /// key means editing `known_hosts` yourself.
    ///
    /// Login tries, in order: the SSH agent, the identity files of `host`
    /// (asking for passphrases), then a saved or typed password
    /// (keyboard-interactive when the server offers no `password` method).
    ///
    /// Dropping the future abandons the attempt.
    pub fn connect(
        host: HostConfig,
        prompts: Arc<dyn Prompts>,
        options: ConnectOptions,
    ) -> impl Future<Output = Result<Session, RemoteError>> + Send + 'static + use<> {
        flatten(runtime::spawn_cancellable(connect(host, prompts, options)))
    }

    /// The host this session is connected to.
    pub fn host(&self) -> &HostConfig {
        &self.shared.host
    }

    /// Whether programs may be run on the host through this session.
    pub fn allows_exec(&self) -> bool {
        self.inner().exec
    }

    /// The connection in use now.
    fn inner(&self) -> Arc<Inner> {
        Arc::clone(
            &self
                .shared
                .current
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    /// Whether `other` is this session, not another to the same host.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }

    /// Whether the connection is still up.
    pub fn is_connected(&self) -> bool {
        let inner = self.inner();
        !inner.closed.load(Ordering::Acquire) && !inner.handle.is_closed()
    }

    /// Whether [`disconnect`](Self::disconnect) ended the connection in use, as opposed to the
    /// link breaking or the host hanging up.
    pub fn is_hung_up(&self) -> bool {
        self.inner().closed.load(Ordering::Acquire)
    }

    /// Makes the connection of `fresh`, a session just made to the same host, the one this
    /// session uses from now on, and hangs up the one it had. Everything holding a clone of
    /// this session carries on over the new connection; `fresh` itself is not needed anymore.
    pub fn reattach(&self, fresh: &Self) {
        let new = fresh.inner();
        let old = std::mem::replace(
            &mut *self
                .shared
                .current
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            new,
        );
        hang_up(old);
    }

    /// Resolves once the connection in use has ended, however it did: the host hung up, the
    /// link broke, or [`disconnect`](Self::disconnect) was called. It holds no part of the
    /// connection, so waiting for it keeps nothing open. A connection that
    /// [`reattach`](Self::reattach) replaced ends too, so what was lost is told apart from what
    /// was replaced with [`is_connected`](Self::is_connected).
    pub fn lost(&self) -> impl Future<Output = ()> + Send + 'static + use<> {
        let mut ended = self.inner().ended.clone();
        async move {
            // A sender that is gone has ended too.
            let _ = ended.wait_for(|ended| *ended).await;
        }
    }

    /// Closes the connection. File systems and commands using it fail
    /// afterwards.
    pub fn disconnect(&self) {
        hang_up(self.inner());
    }

    /// The remote user's home directory as an absolute POSIX path.
    pub fn home_dir(
        &self,
    ) -> impl Future<Output = Result<String, RemoteError>> + Send + 'static + use<> {
        let session = self.clone();
        flatten(runtime::spawn(async move {
            let sftp = session.sftp().await?;
            sftp.canonicalize(".")
                .await
                .map_err(|error| RemoteError::Sftp(error.to_string()))
        }))
    }

    /// Runs a command on its own channel and collects its output. Output
    /// beyond 32 MiB fails with [`RemoteError::OutputTooLarge`].
    pub fn exec(
        &self,
        command: &str,
    ) -> impl Future<Output = Result<ExecOutput, RemoteError>> + Send + 'static + use<> {
        self.exec_limited(command, MAX_EXEC_OUTPUT)
    }

    pub(crate) fn exec_limited(
        &self,
        command: &str,
        limit: usize,
    ) -> impl Future<Output = Result<ExecOutput, RemoteError>> + Send + 'static + use<> {
        let session = self.clone();
        let command = command.to_owned();
        flatten(runtime::spawn_cancellable(async move {
            session.run(command, limit).await
        }))
    }

    /// Runs a command and reports what it prints as it happens, for
    /// programs that produce results over time or never end. Dropping the
    /// stream closes the command's channel.
    pub fn exec_stream(&self, command: &str) -> ExecStream {
        self.spawn(Some(command), None).events
    }

    async fn run(&self, command: String, limit: usize) -> Result<ExecOutput, RemoteError> {
        self.ensure_exec()?;
        let mut channel = self
            .inner()
            .handle
            .channel_open_session()
            .await
            .map_err(ssh_error)?;
        channel.exec(true, command).await.map_err(ssh_error)?;

        let mut output = ExecOutput {
            status: None,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } => output.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, ext: 1 } => {
                    output.stderr.extend_from_slice(&data);
                }
                ChannelMsg::ExitStatus { exit_status } => output.status = Some(exit_status),
                ChannelMsg::Failure => return Err(ssh_error("the server refused the command")),
                _ => {}
            }
            if output.stdout.len() + output.stderr.len() > limit {
                let _ = channel.close().await;
                return Err(RemoteError::OutputTooLarge { limit });
            }
        }
        Ok(output)
    }

    /// A new channel of the connection, for a program to run on.
    pub(crate) async fn open_channel(&self) -> Result<russh::Channel<client::Msg>, RemoteError> {
        self.ensure_exec()?;
        self.inner()
            .handle
            .channel_open_session()
            .await
            .map_err(ssh_error)
    }

    fn ensure_connected(&self) -> Result<(), RemoteError> {
        if self.is_connected() {
            Ok(())
        } else {
            Err(RemoteError::Disconnected)
        }
    }

    /// Fails unless the connection is up and may run programs.
    fn ensure_exec(&self) -> Result<(), RemoteError> {
        self.ensure_connected()?;
        if self.inner().exec {
            Ok(())
        } else {
            Err(RemoteError::ExecDisabled)
        }
    }

    /// The session's SFTP channel, opened on first use and shared by all
    /// users of the session.
    pub(crate) async fn sftp(&self) -> Result<Arc<SftpSession>, RemoteError> {
        self.ensure_connected()?;
        let inner = self.inner();
        let mut slot = inner.sftp.lock().await;
        if let Some(sftp) = slot.as_ref() {
            return Ok(Arc::clone(sftp));
        }
        let open = async {
            let channel = inner
                .handle
                .channel_open_session()
                .await
                .map_err(ssh_error)?;
            channel
                .request_subsystem(true, "sftp")
                .await
                .map_err(ssh_error)?;
            let config = russh_sftp::client::Config {
                request_timeout_secs: SFTP_REQUEST_TIMEOUT_SECS,
                ..Default::default()
            };
            SftpSession::new_with_config(channel.into_stream(), config)
                .await
                .map_err(|error| RemoteError::Sftp(error.to_string()))
        };
        let sftp = tokio::time::timeout(SFTP_OPEN_TIMEOUT, open)
            .await
            .map_err(|_| RemoteError::Timeout)??;
        let sftp = Arc::new(sftp);
        *slot = Some(Arc::clone(&sftp));
        Ok(sftp)
    }

    /// Forgets `stale` so the next [`Session::sftp`] opens a new channel.
    /// Does nothing if another task already replaced it.
    pub(crate) async fn reset_sftp(&self, stale: &Arc<SftpSession>) {
        let inner = self.inner();
        let mut slot = inner.sftp.lock().await;
        if slot
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, stale))
        {
            *slot = None;
        }
    }
}

async fn connect(
    host: HostConfig,
    prompts: Arc<dyn Prompts>,
    options: ConnectOptions,
) -> Result<Session, RemoteError> {
    // Every hop is logged in on before the next one is asked to forward to
    // its successor, so each gets its own host key check and prompts.
    let route = host.route();
    let mut hops: Vec<Handle> = Vec::with_capacity(route.len());
    let mut ended = None;
    for hop in route {
        let stream = open_transport(hop, hops.last(), &options).await?;
        let (handle, hop_ended) = login(hop, stream, &*prompts, &options).await?;
        hops.push(handle);
        ended = Some(hop_ended);
    }
    let (Some(handle), Some(ended)) = (hops.pop(), ended) else {
        return Err(ssh_error("no host to connect to"));
    };
    let exec = options.exec;

    let inner = Inner {
        handle,
        _jumps: hops,
        sftp: tokio::sync::Mutex::new(None),
        closed: AtomicBool::new(false),
        ended,
        exec,
    };
    Ok(Session {
        shared: Arc::new(Shared {
            host,
            current: RwLock::new(Arc::new(inner)),
        }),
    })
}

/// Ends `connection`: what uses it fails from now on.
fn hang_up(connection: Arc<Inner>) {
    connection.closed.store(true, Ordering::Release);
    // Fire and forget: a connection that is already gone needs no goodbye.
    drop(runtime::spawn(async move {
        let _ = connection
            .handle
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
    }));
}

/// The stream that carries the SSH connection to `hop`: forwarded by the
/// previous host, run by its `ProxyCommand`, or a plain socket.
async fn open_transport(
    hop: &HostConfig,
    previous: Option<&Handle>,
    options: &ConnectOptions,
) -> Result<DynStream, RemoteError> {
    let opening = async {
        match (previous, &hop.proxy) {
            (Some(previous), _) => {
                let channel = previous
                    .channel_open_direct_tcpip(
                        hop.host_name.clone(),
                        u32::from(hop.port),
                        "127.0.0.1",
                        0,
                    )
                    .await
                    .map_err(|error| {
                        ssh_error(format!(
                            "cannot reach {} through the jump host: {error}",
                            hop.alias
                        ))
                    })?;
                Ok::<DynStream, RemoteError>(Box::new(channel.into_stream()))
            }
            (None, Some(Proxy::Command(command))) => {
                // The command was filled in with these names, and a shell reads it.
                if !names::is_plain(&hop.host_name) || !names::is_plain(&hop.user) {
                    return Err(ssh_error(format!(
                        "the proxy command is not run for {}: its user or host name has characters a shell would act on",
                        hop.alias
                    )));
                }
                transport::command(command)
            }
            (None, _) => transport::tcp(hop).await,
        }
    };
    tokio::time::timeout(options.timeout, opening)
        .await
        .map_err(|_| RemoteError::Timeout)?
}

/// Runs the handshake over `stream`, checks the host key and authenticates.
async fn login(
    host: &HostConfig,
    stream: DynStream,
    prompts: &dyn Prompts,
    options: &ConnectOptions,
) -> Result<(Handle, tokio::sync::watch::Receiver<bool>), RemoteError> {
    let server_key = Arc::new(Mutex::new(None));
    let (ended, watching) = tokio::sync::watch::channel(false);
    let handler = ClientHandler {
        server_key: Arc::clone(&server_key),
        _ended: Ended(ended),
    };
    let config = Arc::new(client_config(host, options));

    let mut handle = tokio::time::timeout(
        options.timeout,
        client::connect_stream(config, stream, handler),
    )
    .await
    .map_err(|_| RemoteError::Timeout)?
    .map_err(ssh_error)?;

    let key = server_key
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
        .ok_or_else(|| ssh_error("the server presented no host key"))?;

    let outcome = match verify_host_key(host, &key, prompts, &options.known_hosts).await {
        Ok(()) => auth::authenticate(&mut handle, host, prompts, options).await,
        Err(error) => Err(error),
    };
    if let Err(error) = outcome {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        return Err(error);
    }
    Ok((handle, watching))
}

fn client_config(host: &HostConfig, options: &ConnectOptions) -> client::Config {
    let mut config = client::Config {
        keepalive_interval: Some(options.keepalive),
        ..client::Config::default()
    };
    // Offer the algorithms already recorded for this host first, so a server
    // that holds several keys shows the one we know and a swap is noticed.
    let known: Vec<_> = known_host_keys_path(&host.host_name, host.port, &options.known_hosts)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, key)| key_family(&key.algorithm()))
        .collect();
    if !known.is_empty() {
        let mut order = config.preferred.key.to_vec();
        order.sort_by_key(|algorithm| !known.contains(&key_family(algorithm)));
        config.preferred.key = order.into();
    }
    config
}

/// Groups the RSA signature variants, which share one host key.
fn key_family(algorithm: &russh::keys::Algorithm) -> String {
    match algorithm {
        russh::keys::Algorithm::Rsa { .. } => "rsa".to_owned(),
        other => other.to_string(),
    }
}

enum Trust {
    Known,
    Unknown,
    Changed,
}

fn trust_of(known_hosts: &Path, host: &str, port: u16, key: &PublicKey) -> Trust {
    match check_known_hosts_path(host, port, key, known_hosts) {
        Ok(true) => Trust::Known,
        // A key of another type than those recorded is not a first connection: a host that
        // is known presents a key it is known by, so this is a swap.
        Ok(false) if has_recorded_keys(known_hosts, host, port) => Trust::Changed,
        Ok(false) => Trust::Unknown,
        Err(russh::keys::Error::KeyChanged { .. }) => Trust::Changed,
        Err(error) => {
            tracing::warn!(%error, "known_hosts could not be fully read");
            Trust::Unknown
        }
    }
}

fn has_recorded_keys(known_hosts: &Path, host: &str, port: u16) -> bool {
    known_host_keys_path(host, port, known_hosts).is_ok_and(|keys| !keys.is_empty())
}

async fn verify_host_key(
    host: &HostConfig,
    key: &PublicKey,
    prompts: &dyn Prompts,
    known_hosts: &Path,
) -> Result<(), RemoteError> {
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let algorithm = key.algorithm().to_string();
    match trust_of(known_hosts, &host.host_name, host.port, key) {
        Trust::Known => Ok(()),
        Trust::Unknown => {
            let trusted = prompts
                .confirm_host_key(&host.host_name, host.port, &algorithm, &fingerprint, false)
                .await;
            if !trusted {
                return Err(RemoteError::HostKeyRejected);
            }
            if let Err(error) = learn_known_hosts_path(&host.host_name, host.port, key, known_hosts)
            {
                tracing::warn!(%error, path = %known_hosts.display(), "could not record host key");
            }
            Ok(())
        }
        Trust::Changed => {
            // The answer is ignored on purpose: a changed key may be an
            // attack, and overwriting it is the user's decision to make by
            // editing the file.
            let _ = prompts
                .confirm_host_key(&host.host_name, host.port, &algorithm, &fingerprint, true)
                .await;
            Err(RemoteError::HostKeyChanged { fingerprint })
        }
    }
}
