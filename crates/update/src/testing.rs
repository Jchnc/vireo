//! A web server inside the test, for code that fetches over HTTP.
//!
//! It answers `GET` requests for the files it was given on a port of the
//! machine itself, understands `Range` requests the way a file server does,
//! and can be told to drop a connection part way through a file, so that
//! updates are tested against a feed and files without any network.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// A file the server has.
#[derive(Debug, Clone)]
pub struct Served {
    body: Vec<u8>,
    ranges: bool,
    cut_after: Option<usize>,
    etag: Option<String>,
    redirect: Option<String>,
}

impl Served {
    /// A file that answers `Range` requests.
    pub fn new(body: impl Into<Vec<u8>>) -> Self {
        Self {
            body: body.into(),
            ranges: true,
            cut_after: None,
            etag: None,
            redirect: None,
        }
    }

    /// An answer that sends the reader on to `location`.
    pub fn redirect(location: &str) -> Self {
        Self {
            redirect: Some(location.to_owned()),
            ..Self::new(Vec::new())
        }
    }

    /// Gives the file an `ETag`, and answers `304 Not Modified` to a request
    /// that holds it.
    #[must_use]
    pub fn with_etag(mut self, etag: &str) -> Self {
        self.etag = Some(etag.to_owned());
        self
    }

    /// Has the server ignore `Range` requests and send the whole file.
    #[must_use]
    pub fn without_ranges(mut self) -> Self {
        self.ranges = false;
        self
    }

    /// Has the server close the connection after `bytes` of the body, once.
    #[must_use]
    pub fn cut_after(mut self, bytes: usize) -> Self {
        self.cut_after = Some(bytes);
        self
    }
}

/// What a request asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The path.
    pub path: String,
    /// The value of its `Range` header.
    pub range: Option<String>,
    /// The value of its `If-None-Match` header.
    pub if_none_match: Option<String>,
}

type Files = Arc<Mutex<HashMap<String, Served>>>;

/// A server that stops when it is dropped.
pub struct Server {
    address: String,
    files: Files,
    requests: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Starts a server on a free port of the machine.
    ///
    /// # Panics
    /// When no port can be had, which fails the test that asked.
    #[expect(clippy::expect_used, reason = "a test helper")]
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        listener.set_nonblocking(true).expect("a listener");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let files = Files::default();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (files, requests, stop) = (files.clone(), requests.clone(), stop.clone());
            std::thread::spawn(move || accept(&listener, &files, &requests, &stop))
        };
        Self {
            address,
            files,
            requests,
            stop,
            thread: Some(thread),
        }
    }

    /// The address of `path` on this server.
    pub fn url(&self, path: &str) -> String {
        format!("{}/{}", self.address, path.trim_start_matches('/'))
    }

    /// Serves `file` at `path`.
    pub fn serve(&self, path: &str, file: Served) {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(format!("/{}", path.trim_start_matches('/')), file);
    }

    /// Every request so far, oldest first.
    pub fn requests(&self) -> Vec<Request> {
        self.requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn accept(
    listener: &TcpListener,
    files: &Files,
    requests: &Arc<Mutex<Vec<Request>>>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let (files, requests) = (files.clone(), requests.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &files, &requests);
                });
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
}

fn answer(
    stream: TcpStream,
    files: &Files,
    requests: &Arc<Mutex<Vec<Request>>>,
) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
    let mut range = None;
    let mut if_none_match = None;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("range") {
                range = Some(value.trim().to_owned());
            } else if name.eq_ignore_ascii_case("if-none-match") {
                if_none_match = Some(value.trim().to_owned());
            }
        }
    }
    requests
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Request {
            path: path.clone(),
            range: range.clone(),
            if_none_match: if_none_match.clone(),
        });
    let mut stream = stream;
    let file = {
        let mut files = files.lock().unwrap_or_else(PoisonError::into_inner);
        let file = files.get(&path).cloned();
        // A connection is cut once.
        if let Some(served) = files.get_mut(&path) {
            served.cut_after = None;
        }
        file
    };
    let Some(file) = file else {
        stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )?;
        return stream.shutdown(Shutdown::Both);
    };
    if let Some(location) = &file.redirect {
        write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?;
        return stream.shutdown(Shutdown::Both);
    }
    if file.etag.is_some() && file.etag == if_none_match {
        stream.write_all(
            b"HTTP/1.1 304 Not Modified
Content-Length: 0
Connection: close

",
        )?;
        return stream.shutdown(Shutdown::Both);
    }
    respond(&mut stream, &file, range.as_deref())?;
    stream.shutdown(Shutdown::Both)
}

fn respond(stream: &mut TcpStream, file: &Served, range: Option<&str>) -> std::io::Result<()> {
    let total = file.body.len();
    let from = range
        .filter(|_| file.ranges)
        .and_then(|range| range.strip_prefix("bytes="))
        .and_then(|range| range.split('-').next())
        .and_then(|start| start.parse::<usize>().ok());
    let (head, body) = match from {
        Some(from) if from >= total => {
            let head = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            return stream.write_all(head.as_bytes());
        }
        Some(from) => (
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                total - 1,
                total - from
            ),
            &file.body[from..],
        ),
        None => (
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\n{}Connection: close\r\n\r\n",
                file.etag
                    .as_ref()
                    .map_or_else(String::new, |etag| format!("ETag: {etag}\r\n"))
            ),
            &file.body[..],
        ),
    };
    stream.write_all(head.as_bytes())?;
    let sent = file.cut_after.map_or(body.len(), |cut| cut.min(body.len()));
    stream.write_all(&body[..sent])?;
    stream.flush()
}
