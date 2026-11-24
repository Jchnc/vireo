//! The byte streams an SSH connection runs over: a TCP socket, the output of
//! a `ProxyCommand`, or a forwarded channel of a jump host.

use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::config::HostConfig;
use crate::error::RemoteError;

/// Anything an SSH connection can be carried by.
pub(crate) trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// A stream whose concrete type was chosen at run time.
pub(crate) type DynStream = Box<dyn Stream>;

/// Opens a TCP connection to `host`.
pub(crate) async fn tcp(host: &HostConfig) -> Result<DynStream, RemoteError> {
    let socket = tokio::net::TcpStream::connect((host.host_name.as_str(), host.port))
        .await
        .map_err(RemoteError::Connect)?;
    // Small request/reply packets dominate; Nagle's delay would add latency
    // to every one.
    let _ = socket.set_nodelay(true);
    Ok(Box::new(socket))
}

/// Runs `command` through the shell and talks to the host over its standard
/// input and output, as OpenSSH does for `ProxyCommand`. The process is
/// killed when the stream is dropped.
pub(crate) fn command(command: &str) -> Result<DynStream, RemoteError> {
    let mut process = shell(command);
    process
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // A proxy's complaints would otherwise scribble over the terminal
        // Vireo was started from.
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = process.spawn().map_err(RemoteError::Connect)?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(RemoteError::Connect(io::Error::other(
            "the proxy command has no standard streams",
        )));
    };
    Ok(Box::new(ProcessStream {
        stdin,
        stdout,
        _child: child,
    }))
}

#[cfg(windows)]
fn shell(command: &str) -> Command {
    // Windows only knows one command line string, so cmd gets it verbatim.
    let mut process = Command::new("cmd");
    process
        .arg("/C")
        .raw_arg(command)
        .creation_flags(CREATE_NO_WINDOW);
    process
}

#[cfg(not(windows))]
fn shell(command: &str) -> Command {
    let mut process = Command::new("sh");
    process.arg("-c").arg(command);
    process
}

/// Keeps the proxy from opening a console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A child process seen as one duplex stream.
struct ProcessStream {
    stdin: ChildStdin,
    stdout: ChildStdout,
    /// Held so the process lives as long as the connection does.
    _child: Child,
}

impl AsyncRead for ProcessStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProcessStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}
