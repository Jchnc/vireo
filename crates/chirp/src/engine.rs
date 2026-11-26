//! Sending: one request on a thread of its own, with the redirects, cookies, timeouts, proxy and
//! cancellation a tool for testing servers needs, and the body of the answer as it arrives.
//!
//! The exchange rides on `ureq`, which the updater already uses. Redirects are followed here, not
//! by `ureq`, so each hop is seen and shown, a `POST` becomes a `GET` where the rules say so, and
//! the credentials of a request do not follow it to another site.

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use thiserror::Error;
use url::Url;

use crate::cookies::{Cookie, CookieJar};
use crate::model::{Header, media_type};
use crate::prepare::Prepared;

/// The pieces a body is read in.
const CHUNK: usize = 16 * 1024;

/// How the engine goes about a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Follow redirects; a request's own `# @no-redirect` wins.
    pub follow_redirects: bool,
    /// How many redirects are followed before the request is given up.
    pub max_redirects: u32,
    /// How long the whole exchange may take, redirects and the body included. A stream of
    /// server-sent events is only held to it until its headers arrive.
    pub timeout: Duration,
    /// Check the certificate of a server over TLS.
    pub verify_tls: bool,
    /// Files of certificate authorities to trust besides those of the system.
    pub ca_files: Vec<PathBuf>,
    /// Send the cookies of the session, and keep those that come back.
    pub cookies: bool,
    /// Where the proxy is.
    pub proxy: ProxyMode,
    /// How much of a body is kept; the rest is not read.
    pub max_body: usize,
    /// What the `User-Agent` header says unless the request sets it.
    pub user_agent: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            follow_redirects: true,
            max_redirects: 10,
            timeout: Duration::from_secs(30),
            verify_tls: true,
            ca_files: Vec::new(),
            cookies: true,
            proxy: ProxyMode::Environment,
            max_body: 64 << 20,
            user_agent: concat!("Vireo/", env!("CARGO_PKG_VERSION")).to_owned(),
        }
    }
}

/// Where the requests go through.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ProxyMode {
    /// The proxy the environment names (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, and
    /// `NO_PROXY` for the hosts that go direct).
    #[default]
    Environment,
    /// No proxy.
    Direct,
    /// This proxy, as `http://host:port`.
    Url(String),
}

/// The cookies and the like that requests sent one after another share.
#[derive(Debug, Default)]
pub struct Session {
    cookies: Mutex<CookieJar>,
}

impl Session {
    /// The cookies held, in the order they were set.
    pub fn cookies(&self) -> Vec<Cookie> {
        self.jar().cookies().to_vec()
    }

    /// Forgets every cookie.
    pub fn clear_cookies(&self) {
        self.jar().clear();
    }

    fn jar(&self) -> std::sync::MutexGuard<'_, CookieJar> {
        self.cookies.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A way to stop a request that is on its way.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    /// Stops the request: it ends as soon as the engine looks, which is between the pieces of a
    /// body and between redirects.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether it was asked to stop.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// A redirect that was followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    /// The status that sent the request on.
    pub status: u16,
    /// The address that answered it.
    pub url: String,
    /// Where it said to go.
    pub location: String,
}

/// What an answer says before its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    /// The status code.
    pub status: u16,
    /// The words of the status: `OK`, `Not Found`.
    pub reason: String,
    /// The protocol: `HTTP/1.1`.
    pub version: String,
    /// The address that answered, after the redirects.
    pub url: String,
    /// The headers, with their names in the usual capitals.
    pub headers: Vec<Header>,
    /// The redirects that were followed to get here.
    pub hops: Vec<Hop>,
    /// How long it took to get here.
    pub elapsed: Duration,
}

impl Head {
    /// The value of the first header called `name`.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .map(|header| header.value.as_str())
    }

    /// The media type of the body, in lower case, without its parameters.
    pub fn media_type(&self) -> Option<String> {
        self.header("content-type")
            .map(|value| media_type(value).to_ascii_lowercase())
    }

    /// Whether the body is a stream of server-sent events.
    pub fn is_event_stream(&self) -> bool {
        self.media_type().as_deref() == Some("text/event-stream")
    }
}

/// A whole answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// What came before the body.
    pub head: Head,
    /// The body, as much as was kept.
    pub body: Vec<u8>,
    /// Whether the body is longer than what was kept.
    pub truncated: bool,
    /// Why the body ends early, when it does: a timeout, a connection that broke or a
    /// cancellation. What arrived is kept.
    pub interrupted: Option<String>,
    /// How long the whole exchange took.
    pub elapsed: Duration,
}

/// Why a request got no answer.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum SendError {
    /// It was cancelled.
    #[error("Cancelled")]
    Cancelled,
    /// It took longer than the timeout.
    #[error("No answer in {0} seconds")]
    Timeout(u64),
    /// The server could not be reached or spoke wrongly.
    #[error("{0}")]
    Connection(String),
    /// The redirects did not end.
    #[error("More than {0} redirects")]
    TooManyRedirects(u32),
    /// The request is not one: a header with no valid name, for one.
    #[error("{0}")]
    Invalid(String),
}

/// What an observer of a request is told as it goes.
pub enum Update<'a> {
    /// The status and headers arrived.
    Head(&'a Head),
    /// A piece of the body of a stream of events arrived.
    Chunk(&'a [u8]),
}

/// What the thread of [`spawn`] reports.
#[derive(Debug)]
pub enum Event {
    /// The status and headers arrived.
    Head(Head),
    /// A piece of a stream of events arrived.
    Chunk(Vec<u8>),
    /// It is over.
    Done(Result<Response, SendError>),
}

/// Sends `prepared` on a thread of its own. `sink` is called there with what happens, ending
/// with [`Event::Done`]; the returned handle cancels it.
pub fn spawn(
    session: Arc<Session>,
    prepared: Prepared,
    options: Options,
    mut sink: impl FnMut(Event) + Send + 'static,
) -> Cancel {
    let cancel = Cancel::default();
    let handle = cancel.clone();
    let started = std::thread::Builder::new()
        .name("vireo-chirp-send".to_owned())
        .spawn(move || {
            let result = send(
                &session,
                &prepared,
                &options,
                &handle,
                &mut |update| match update {
                    Update::Head(head) => sink(Event::Head(head.clone())),
                    Update::Chunk(chunk) => sink(Event::Chunk(chunk.to_vec())),
                },
            );
            sink(Event::Done(result));
        });
    if let Err(error) = started {
        tracing::error!(%error, "a request thread could not be started");
    }
    cancel
}

/// Sends `prepared` and waits for the answer, telling `observe` of the head and, for a stream of
/// events, of each piece of the body.
///
/// # Errors
/// When there is no answer: the server cannot be reached, the request times out or is cancelled,
/// or the redirects do not end. A body that breaks off is not an error: see
/// [`Response::interrupted`].
pub fn send(
    session: &Session,
    prepared: &Prepared,
    options: &Options,
    cancel: &Cancel,
    observe: &mut dyn FnMut(Update<'_>),
) -> Result<Response, SendError> {
    let started = Instant::now();
    let timeout = prepared.settings.timeout.unwrap_or(options.timeout);
    let follow = prepared
        .settings
        .follow_redirects
        .unwrap_or(options.follow_redirects);
    let use_cookies = options.cookies && prepared.settings.use_cookies.unwrap_or(true);
    let streaming_asked = prepared
        .header("accept")
        .is_some_and(|accept| accept.contains("text/event-stream"));
    let mut method = prepared.method.clone();
    let mut url =
        Url::parse(&prepared.url).map_err(|error| SendError::Invalid(error.to_string()))?;
    let mut headers = prepared.headers.clone();
    let mut body = prepared.body.clone();
    let mut hops: Vec<Hop> = Vec::new();
    let roots = if options.ca_files.is_empty() {
        None
    } else {
        Some(crate::tls::roots(&options.ca_files).map_err(SendError::Invalid)?)
    };
    loop {
        if cancel.is_cancelled() {
            return Err(SendError::Cancelled);
        }
        let left = timeout.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(SendError::Timeout(timeout.as_secs()));
        }
        let mut sent = headers.clone();
        if use_cookies
            && !sent
                .iter()
                .any(|header| header.name.eq_ignore_ascii_case("cookie"))
            && let Some(cookie) = session.jar().header_for(&url)
        {
            sent.push(Header::new("Cookie", cookie));
        }
        let agent = agent(options, roots.as_ref(), left, streaming_asked)?;
        let request = build(&method, &url, &sent, &body)?;
        let response = agent
            .run(request)
            .map_err(|error| failure(&error, &url, timeout))?;
        if use_cookies {
            for value in response.headers().get_all("set-cookie") {
                if let Ok(text) = value.to_str() {
                    session.jar().store(&url, text);
                }
            }
        }
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if follow
            && matches!(status, 301 | 302 | 303 | 307 | 308)
            && let Some(location) = location
        {
            let next = url.join(&location).map_err(|error| {
                SendError::Invalid(format!("Bad redirect to {location}: {error}"))
            })?;
            if u32::try_from(hops.len()).unwrap_or(u32::MAX) >= options.max_redirects {
                return Err(SendError::TooManyRedirects(options.max_redirects));
            }
            hops.push(Hop {
                status,
                url: url.to_string(),
                location,
            });
            redirect(status, &mut method, &mut headers, &mut body, &url, &next);
            url = next;
            continue;
        }
        return Ok(read_answer(
            response, &url, hops, started, options, cancel, observe,
        ));
    }
}

/// What a redirect changes in the request that follows it.
fn redirect(
    status: u16,
    method: &mut String,
    headers: &mut Vec<Header>,
    body: &mut Vec<u8>,
    from: &Url,
    to: &Url,
) {
    let becomes_get = match status {
        303 => method != "HEAD",
        301 | 302 => method == "POST",
        _ => false,
    };
    if becomes_get {
        "GET".clone_into(method);
        body.clear();
        headers.retain(|header| {
            !["content-type", "content-length", "transfer-encoding"]
                .iter()
                .any(|name| header.name.eq_ignore_ascii_case(name))
        });
    }
    if from.origin() != to.origin() {
        headers.retain(|header| {
            !["authorization", "cookie", "proxy-authorization"]
                .iter()
                .any(|name| header.name.eq_ignore_ascii_case(name))
        });
    }
}

/// An agent with the settings of one hop of a request. It never follows a redirect, and an
/// answer of any status is an answer.
fn agent(
    options: &Options,
    roots: Option<&ureq::tls::RootCerts>,
    left: Duration,
    streaming: bool,
) -> Result<ureq::Agent, SendError> {
    let mut tls = ureq::tls::TlsConfig::builder().disable_verification(!options.verify_tls);
    if let Some(roots) = roots {
        tls = tls.root_certs(roots.clone());
    }
    let mut builder = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .https_only(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .allow_non_standard_methods(true)
        .user_agent(options.user_agent.clone())
        .timeout_connect(Some(left.min(Duration::from_secs(30))))
        .tls_config(tls.build());
    builder = if streaming {
        // A stream has no end to wait for: only the headers are timed.
        builder
            .timeout_global(None)
            .timeout_recv_response(Some(left))
    } else {
        builder.timeout_global(Some(left))
    };
    builder = match &options.proxy {
        ProxyMode::Environment => builder,
        ProxyMode::Direct => builder.proxy(None),
        ProxyMode::Url(address) => builder
            .proxy(Some(ureq::Proxy::new(address).map_err(|_| {
                SendError::Invalid(format!("{address} is not a proxy address"))
            })?)),
    };
    Ok(builder.build().into())
}

fn build(
    method: &str,
    url: &Url,
    headers: &[Header],
    body: &[u8],
) -> Result<ureq::http::Request<Vec<u8>>, SendError> {
    let mut builder = ureq::http::Request::builder()
        .method(method)
        .uri(url.as_str());
    for header in headers {
        builder = builder.header(header.name.as_str(), header.value.as_str());
    }
    builder
        .body(body.to_vec())
        .map_err(|error| SendError::Invalid(error.to_string()))
}

/// Reads the head and the body of the answer to the last hop.
fn read_answer(
    response: ureq::http::Response<ureq::Body>,
    url: &Url,
    hops: Vec<Hop>,
    started: Instant,
    options: &Options,
    cancel: &Cancel,
    observe: &mut dyn FnMut(Update<'_>),
) -> Response {
    let status = response.status();
    let head = Head {
        status: status.as_u16(),
        reason: status.canonical_reason().unwrap_or_default().to_owned(),
        version: format!("{:?}", response.version()),
        url: url.to_string(),
        headers: response
            .headers()
            .iter()
            .map(|(name, value)| {
                Header::new(
                    title_case(name.as_str()),
                    String::from_utf8_lossy(value.as_bytes()),
                )
            })
            .collect(),
        hops,
        elapsed: started.elapsed(),
    };
    let streaming = head.is_event_stream();
    observe(Update::Head(&head));
    let mut reader = response.into_body().into_reader();
    let mut body = Vec::new();
    let mut buffer = vec![0_u8; CHUNK];
    let (mut truncated, mut interrupted) = (false, None);
    loop {
        if cancel.is_cancelled() {
            interrupted = Some("Cancelled".to_owned());
            break;
        }
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                let room = options.max_body.saturating_sub(body.len());
                body.extend_from_slice(&buffer[..count.min(room)]);
                if streaming {
                    observe(Update::Chunk(&buffer[..count]));
                }
                if count > room {
                    truncated = true;
                    break;
                }
            }
            Err(error) => {
                interrupted = Some(io_message(&error));
                break;
            }
        }
    }
    Response {
        head,
        body,
        truncated,
        interrupted,
        elapsed: started.elapsed(),
    }
}

/// `content-type` as `Content-Type`.
fn title_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut capital = true;
    for ch in name.chars() {
        out.push(if capital { ch.to_ascii_uppercase() } else { ch });
        capital = ch == '-';
    }
    out
}

fn io_message(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::TimedOut => "The server stopped sending".to_owned(),
        _ => error.to_string(),
    }
}

/// What a failed request says, in the words of a person using the tool.
fn failure(error: &ureq::Error, url: &Url, timeout: Duration) -> SendError {
    let host = url.host_str().unwrap_or_default();
    let place = match url.port_or_known_default() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    match error {
        ureq::Error::Timeout(_) => SendError::Timeout(timeout.as_secs()),
        ureq::Error::HostNotFound => {
            SendError::Connection(format!("Could not find the host {host}"))
        }
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            SendError::Connection(format!(
                "Connection refused by {place}. Is the server running?"
            ))
        }
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::TimedOut => {
            SendError::Timeout(timeout.as_secs())
        }
        ureq::Error::Http(_) | ureq::Error::BadUri(_) => SendError::Invalid(error.to_string()),
        other => SendError::Connection(format!("{other} ({place})")),
    }
}
