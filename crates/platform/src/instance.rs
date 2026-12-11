//! One running Vireo per profile: a second launch hands what it was asked
//! to open to the running one and exits.
//!
//! The running instance listens on a named pipe on Windows and on a Unix
//! socket elsewhere, named after the profile's configuration folder so that
//! separate profiles never talk to each other. A launch first tries to send
//! its [`Request`]; only when nobody answers does it become the instance
//! and start listening. Each message is one line of JSON, answered with
//! `ok` once it has been passed on.

use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _};

/// The longest message accepted, so a stray writer cannot fill memory.
const MAX_MESSAGE: u64 = 1 << 20;
/// How long a connection may take to deliver its message.
const READ_LIMIT: Duration = Duration::from_secs(5);
/// How long a launch waits for the instance to answer, or for the pipe
/// to have room for it.
const SEND_LIMIT: Duration = Duration::from_secs(3);
/// How long becoming the instance may take before it is given up on.
const BIND_LIMIT: Duration = Duration::from_secs(3);
/// The answer to a message that was passed on.
const ACCEPTED: &str = "ok";

/// What a launch asks the running instance to do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The folders and files to open, as absolute paths. With none the
    /// instance only comes to the front.
    #[serde(default)]
    pub open: Vec<PathBuf>,
    /// The web addresses to show in a browser tab. An instance of an earlier version that does
    /// not know the field only comes to the front.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    /// In which window what is opened goes. An instance of an earlier version that does not know
    /// the field opens a folder in a window of its own.
    #[serde(default, skip_serializing_if = "WindowChoice::is_settings")]
    pub window: WindowChoice,
}

/// Which window a launch asks the running instance to open a folder or a file in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowChoice {
    /// As the settings say: a folder replaces the folder of the window used last, or opens in a
    /// new window when `window.open_folders_in_new_window` is on.
    #[default]
    Settings,
    /// In a new window.
    New,
    /// In the window used last, whatever the settings say.
    Reuse,
}

impl WindowChoice {
    /// Whether the settings decide, which is what a request that says nothing means.
    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde passes a reference"
    )]
    fn is_settings(&self) -> bool {
        *self == Self::Settings
    }
}

/// Why a message could not be read.
#[derive(Debug, PartialEq, Eq)]
pub struct DecodeError(String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not a request: {}", self.0)
    }
}

impl std::error::Error for DecodeError {}

impl Request {
    /// A request to open `paths`.
    pub fn open(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self {
            open: paths.into_iter().collect(),
            urls: Vec::new(),
            window: WindowChoice::Settings,
        }
    }

    /// The request with the web addresses `urls` to show as well.
    #[must_use]
    pub fn with_urls(mut self, urls: impl IntoIterator<Item = String>) -> Self {
        self.urls = urls.into_iter().collect();
        self
    }

    /// The request with `window` as the window to open in.
    #[must_use]
    pub fn with_window(mut self, window: WindowChoice) -> Self {
        self.window = window;
        self
    }

    /// The message to send: one line of JSON, with its line break.
    pub fn encode(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_else(|_| "{}".to_owned());
        line.push('\n');
        line
    }

    /// Reads a message written by [`Request::encode`].
    pub fn decode(line: &str) -> Result<Self, DecodeError> {
        serde_json::from_str(line.trim()).map_err(|err| DecodeError(err.to_string()))
    }
}

/// Where the running instance of a profile can be reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    name: String,
}

impl Endpoint {
    /// The endpoint of the profile kept in `profile`: the same folder
    /// always has the same endpoint, and another folder another one.
    pub fn for_profile(profile: &Path) -> Self {
        // FNV-1a: stable across runs and builds, unlike the standard hasher.
        let hash = profile
            .to_string_lossy()
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        Self::named(&format!("vireo-{hash:016x}"))
    }

    /// An endpoint of the given name.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
        }
    }

    /// The name, which the profile's folder decides.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// What a launch is to do once it has tried to reach the instance.
pub enum Role {
    /// The running instance took the request; this process has nothing
    /// left to do.
    Delegated,
    /// This process is the instance. Later launches reach the handler
    /// given to [`claim`] for as long as the guard lives.
    Primary(Server),
}

/// Keeps the endpoint of the instance, and removes it when dropped.
pub struct Server {
    endpoint: Option<Endpoint>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(endpoint) = &self.endpoint {
            platform::cleanup(endpoint);
        }
    }
}

/// Sends `request` to the instance at `endpoint`, or becomes it.
///
/// `handler` is called, on a thread of its own, for the requests of the
/// launches that follow. When the endpoint cannot be set up the process
/// still runs, as an instance nobody can reach.
pub fn claim(
    endpoint: &Endpoint,
    request: &Request,
    handler: impl Fn(Request) + Send + Sync + 'static,
) -> Role {
    if send(endpoint, request).is_ok() {
        return Role::Delegated;
    }
    let handler: Arc<dyn Fn(Request) + Send + Sync> = Arc::new(handler);
    match listen(endpoint, &handler) {
        Ok(()) => Role::Primary(Server {
            endpoint: Some(endpoint.clone()),
        }),
        // Another launch became the instance first.
        Err(err) if err.kind() == io::ErrorKind::AddrInUse => {
            if send(endpoint, request).is_ok() {
                return Role::Delegated;
            }
            tracing::warn!("another Vireo owns {} but did not answer", endpoint.name());
            Role::Primary(Server { endpoint: None })
        }
        Err(err) => {
            tracing::warn!("cannot listen for other launches: {err}");
            Role::Primary(Server { endpoint: None })
        }
    }
}

/// Tells the instance at `endpoint` to handle `request`.
fn send(endpoint: &Endpoint, request: &Request) -> io::Result<()> {
    let mut stream = platform::connect(endpoint, SEND_LIMIT)?;
    stream.write_all(request.encode().as_bytes())?;
    stream.flush()?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    if answer.trim() == ACCEPTED {
        Ok(())
    } else {
        Err(io::Error::other(format!("unexpected answer: {answer:?}")))
    }
}

/// Starts the thread that accepts connections, once the endpoint is
/// bound.
fn listen(endpoint: &Endpoint, handler: &Arc<dyn Fn(Request) + Send + Sync>) -> io::Result<()> {
    let (bound, ready) = mpsc::channel();
    let (endpoint, handler) = (endpoint.clone(), Arc::clone(handler));
    std::thread::Builder::new()
        .name("instance".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = bound.send(Err(err));
                    return;
                }
            };
            runtime.block_on(platform::serve(&endpoint, handler, bound));
        })?;
    ready
        .recv_timeout(BIND_LIMIT)
        .unwrap_or_else(|_| Err(io::Error::other("the endpoint was not ready in time")))
}

/// Reads one message from `stream`, passes it to `handler` and answers.
async fn answer<S>(stream: S, handler: &(dyn Fn(Request) + Send + Sync))
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut line = String::new();
    let mut reader = tokio::io::BufReader::new(tokio::io::AsyncReadExt::take(read, MAX_MESSAGE));
    let read = tokio::time::timeout(READ_LIMIT, reader.read_line(&mut line)).await;
    let reply = match read {
        Ok(Ok(count)) if count > 0 => match Request::decode(&line) {
            Ok(request) => {
                handler(request);
                ACCEPTED.to_owned()
            }
            Err(err) => err.to_string().replace('\n', " "),
        },
        _ => return,
    };
    let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
    let _ = write.flush().await;
}

#[cfg(windows)]
mod platform {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::sync::Arc;
    use std::sync::mpsc::Sender;
    use std::time::{Duration, Instant};

    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};

    use super::{Endpoint, Request, answer};
    use crate::pipe_peer;

    /// The error code of a pipe whose instances all have a client.
    const PIPE_BUSY: i32 = 231;

    fn path(endpoint: &Endpoint) -> String {
        format!(r"\\.\pipe\{}", endpoint.name())
    }

    /// Opens the pipe, waiting for a free instance for at most `limit`. Only a pipe that a process
    /// of the same user serves is used: its name can be worked out by anyone, so another user of
    /// the machine could have made it first, and would be told what the launch opens.
    pub(super) fn connect(endpoint: &Endpoint, limit: Duration) -> io::Result<File> {
        let started = Instant::now();
        let pipe = loop {
            match OpenOptions::new()
                .read(true)
                .write(true)
                // The server learns who connects, but cannot act as that user.
                .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
                .open(path(endpoint))
            {
                Err(err) if err.raw_os_error() == Some(PIPE_BUSY) && started.elapsed() < limit => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                other => break other?,
            }
        };
        if pipe_peer::served_by_me(&pipe)? {
            Ok(pipe)
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the pipe is served by another user",
            ))
        }
    }

    pub(super) async fn serve(
        endpoint: &Endpoint,
        handler: Arc<dyn Fn(Request) + Send + Sync>,
        bound: Sender<io::Result<()>>,
    ) {
        let name = path(endpoint);
        let mut server = match ServerOptions::new().first_pipe_instance(true).create(&name) {
            Ok(server) => {
                let _ = bound.send(Ok(()));
                server
            }
            Err(err) => {
                // Taking a name that is in use is denied, not refused.
                let kind = if err.kind() == io::ErrorKind::PermissionDenied {
                    io::ErrorKind::AddrInUse
                } else {
                    err.kind()
                };
                let _ = bound.send(Err(io::Error::new(kind, err)));
                return;
            }
        };
        loop {
            if let Err(err) = server.connect().await {
                tracing::warn!("a launch could not connect: {err}");
                return;
            }
            let connected = server;
            // The next instance first, so a launch right behind finds one.
            server = match ServerOptions::new().create(&name) {
                Ok(next) => next,
                Err(err) => {
                    tracing::warn!("cannot wait for more launches: {err}");
                    return;
                }
            };
            let handler = Arc::clone(&handler);
            tokio::spawn(async move { answer(connected, handler.as_ref()).await });
        }
    }

    /// The pipe goes away with the process.
    pub(super) fn cleanup(_: &Endpoint) {}
}

#[cfg(unix)]
mod platform {
    use std::io;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::mpsc::Sender;
    use std::time::Duration;

    use tokio::net::UnixListener;

    use super::{Endpoint, Request, answer};

    /// Whether only the person running this process can make or remove entries in `dir`.
    fn is_private(dir: &Path) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(dir).is_ok_and(|meta| {
            meta.is_dir()
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o022 == 0
        })
    }

    /// The folder the socket is in. Another user must not be able to put a socket of their own
    /// there, which would be told what each launch opens, so this is the runtime folder of the
    /// session when that is the person's own, and a folder made for them otherwise, never the
    /// temporary folder everyone shares.
    fn folder() -> io::Result<PathBuf> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute() && is_private(dir));
        if let Some(runtime) = runtime {
            return Ok(runtime);
        }
        let folder = crate::private::user_dir("instance");
        crate::private::make_private_dir(&folder)?;
        Ok(folder)
    }

    fn path(endpoint: &Endpoint) -> io::Result<PathBuf> {
        Ok(folder()?.join(format!("{}.sock", endpoint.name())))
    }

    pub(super) fn connect(endpoint: &Endpoint, limit: Duration) -> io::Result<UnixStream> {
        let stream = UnixStream::connect(path(endpoint)?)?;
        stream.set_read_timeout(Some(limit))?;
        stream.set_write_timeout(Some(limit))?;
        Ok(stream)
    }

    pub(super) async fn serve(
        endpoint: &Endpoint,
        handler: Arc<dyn Fn(Request) + Send + Sync>,
        bound: Sender<io::Result<()>>,
    ) {
        let path = match path(endpoint) {
            Ok(path) => path,
            Err(err) => {
                let _ = bound.send(Err(err));
                return;
            }
        };
        // Nobody answered, so a file left here belongs to an instance that
        // did not get to clean up.
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(listener) => listener,
            Err(err) => {
                let _ = bound.send(Err(err));
                return;
            }
        };
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        let _ = bound.send(Ok(()));
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let handler = Arc::clone(&handler);
                    tokio::spawn(async move { answer(stream, handler.as_ref()).await });
                }
                Err(err) => {
                    tracing::warn!("cannot accept a launch: {err}");
                    return;
                }
            }
        }
    }

    pub(super) fn cleanup(endpoint: &Endpoint) {
        if let Ok(path) = path(endpoint) {
            let _ = std::fs::remove_file(path);
        }
    }

    #[cfg(test)]
    mod tests {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;

        use super::is_private;

        #[test]
        fn only_a_folder_that_others_cannot_change_is_trusted() {
            let root = tempfile::tempdir().expect("a folder");
            let dir = root.path().join("runtime");
            fs::create_dir(&dir).expect("a folder");
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("a mode");
            assert!(is_private(&dir));
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).expect("a mode");
            assert!(!is_private(&dir));
            assert!(!is_private(&dir.join("missing")));
            let file = root.path().join("file");
            fs::write(&file, "x").expect("a file");
            assert!(!is_private(&file));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn a_request_is_one_line_that_reads_back() {
        let request = Request::open([PathBuf::from("/work/api"), PathBuf::from("/work/web")]);
        let line = request.encode();
        assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
        assert_eq!(Request::decode(&line), Ok(request));
    }

    #[test]
    fn paths_with_quotes_and_line_breaks_stay_on_one_line() {
        let request = Request::open([PathBuf::from("/odd \"name\"\nwith a break")]);
        let line = request.encode();
        assert_eq!(line.matches('\n').count(), 1);
        assert_eq!(Request::decode(&line), Ok(request));
    }

    #[test]
    fn a_request_without_paths_only_asks_to_come_to_the_front() {
        assert_eq!(Request::decode("{}\n"), Ok(Request::default()));
        assert_eq!(
            Request::decode(&Request::default().encode()),
            Ok(Request::default())
        );
    }

    #[test]
    fn web_addresses_travel_with_the_paths_and_are_left_out_when_there_are_none() {
        let request = Request::open([PathBuf::from("/work/api")])
            .with_urls(["https://example.com/a?b=1".to_owned()]);
        assert_eq!(Request::decode(&request.encode()), Ok(request));
        // What an earlier version wrote and read has no such field.
        let plain = Request::open([PathBuf::from("/a")]).encode();
        assert!(!plain.contains("urls"), "{plain}");
        assert_eq!(
            Request::decode(r#"{"open":["/a"]}"#).expect("reads").urls,
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_window_asked_for_travels_and_is_left_out_when_the_settings_decide() {
        for window in [WindowChoice::New, WindowChoice::Reuse] {
            let request = Request::open([PathBuf::from("/work/api")]).with_window(window);
            assert_eq!(Request::decode(&request.encode()), Ok(request));
        }
        let plain = Request::open([PathBuf::from("/a")]).encode();
        assert!(!plain.contains("window"), "{plain}");
        // What an earlier version wrote has no such field.
        assert_eq!(
            Request::decode(r#"{"open":["/a"]}"#).expect("reads").window,
            WindowChoice::Settings
        );
    }

    #[test]
    fn what_a_later_version_adds_is_ignored() {
        let request = Request::decode(r#"{"open":["/a"],"focus":true}"#).expect("reads");
        assert_eq!(request.open, [PathBuf::from("/a")]);
    }

    #[test]
    fn text_that_is_not_a_request_is_refused() {
        assert!(Request::decode("hello").is_err());
        assert!(Request::decode("").is_err());
        assert!(Request::decode(r#"{"open":"/a"}"#).is_err());
    }

    #[test]
    fn a_profile_always_has_the_same_endpoint_and_others_have_theirs() {
        let a = Endpoint::for_profile(Path::new("/home/me/.config/vireo"));
        assert_eq!(
            a,
            Endpoint::for_profile(Path::new("/home/me/.config/vireo"))
        );
        assert_ne!(a, Endpoint::for_profile(Path::new("/tmp/qa-profile")));
        assert!(a.name().starts_with("vireo-") && a.name().len() == "vireo-".len() + 16);
    }

    async fn exchange(message: &str) -> (Vec<Request>, String) {
        let (mut client, server) = tokio::io::duplex(4096);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let task = tokio::spawn(async move {
            answer(server, &move |request| {
                record.lock().expect("lock").push(request);
            })
            .await;
        });
        client.write_all(message.as_bytes()).await.expect("writes");
        let mut reply = String::new();
        tokio::io::AsyncBufReadExt::read_line(&mut tokio::io::BufReader::new(client), &mut reply)
            .await
            .expect("reads");
        task.await.expect("finishes");
        let requests = seen.lock().expect("lock").clone();
        (requests, reply)
    }

    #[tokio::test]
    async fn a_message_is_passed_on_and_answered() {
        let request = Request::open([PathBuf::from("/work/api")]);
        let (seen, reply) = exchange(&request.encode()).await;
        assert_eq!(seen, [request]);
        assert_eq!(reply.trim(), ACCEPTED);
    }

    #[tokio::test]
    async fn a_message_that_cannot_be_read_is_not_passed_on() {
        let (seen, reply) = exchange("garbage\n").await;
        assert_eq!(seen, Vec::<Request>::new());
        assert_ne!(reply.trim(), ACCEPTED);
        assert_ne!(reply, "");
    }

    #[test]
    fn the_second_launch_hands_over_and_the_first_receives() {
        let name = format!("vireo-test-{}-{}", std::process::id(), line!());
        let endpoint = Endpoint::named(&name);
        let (sender, receiver) = mpsc::channel();
        let sender = Mutex::new(sender);
        let first = claim(&endpoint, &Request::default(), move |request| {
            let _ = sender.lock().expect("lock").send(request);
        });
        let Role::Primary(_guard) = first else {
            panic!("the first launch is the instance");
        };
        let asked = Request::open([PathBuf::from("/work/api")]);
        let second = claim(&endpoint, &asked, |_| panic!("not the instance"));
        assert!(matches!(second, Role::Delegated));
        assert_eq!(
            receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("a request"),
            asked
        );
    }
}
