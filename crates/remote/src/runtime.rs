//! The crate's private tokio runtime.
//!
//! The application has no tokio, so every network task runs on one small
//! runtime owned here. Public futures are plain `Future`s fed through a
//! oneshot channel, so any executor can poll them.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::OnceLock;
use std::task::{Context, Poll};

use futures::channel::oneshot;
use tokio::runtime::{Builder, Runtime};
use tokio::task::JoinHandle;

static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();

const WORKER_THREADS: usize = 2;

/// The shared runtime, created on first use.
pub(crate) fn runtime() -> io::Result<&'static Runtime> {
    RUNTIME
        .get_or_init(|| {
            Builder::new_multi_thread()
                .worker_threads(WORKER_THREADS)
                .thread_name("vireo-ssh")
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|message| io::Error::other(message.clone()))
}

/// The task was dropped before it produced a value, which only happens when
/// it panicked, was aborted or the runtime could not start.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lost;

/// A spawned task seen from any executor.
pub(crate) struct Task<T> {
    receiver: oneshot::Receiver<T>,
    abort: Option<JoinHandle<()>>,
}

impl<T> Future for Task<T> {
    type Output = Result<T, Lost>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.receiver)
            .poll(cx)
            .map(|result| result.map_err(|_| Lost))
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.abort.take() {
            handle.abort();
        }
    }
}

fn spawn_inner<T, F>(future: F, abort_on_drop: bool) -> Task<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    let (sender, receiver) = oneshot::channel();
    let handle = match runtime() {
        Ok(runtime) => Some(runtime.spawn(async move {
            // The receiver is gone when the caller stopped waiting.
            let _ = sender.send(future.await);
        })),
        Err(error) => {
            tracing::error!(%error, "ssh runtime unavailable");
            None
        }
    };
    Task {
        receiver,
        abort: if abort_on_drop { handle } else { None },
    }
}

/// Runs `future` to completion even if the caller stops waiting for it, so a
/// half-applied file operation is not cut short.
pub(crate) fn spawn<T, F>(future: F) -> Task<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    spawn_inner(future, false)
}

/// Runs `future` and cancels it when the returned task is dropped.
pub(crate) fn spawn_cancellable<T, F>(future: F) -> Task<T>
where
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
{
    spawn_inner(future, true)
}

/// Runs blocking work (keyring access) off the async workers.
pub(crate) async fn blocking<T, F>(work: F) -> Option<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work).await.ok()
}
