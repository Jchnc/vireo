//! The thread that runs GTK, and how work gets onto it.
//!
//! GTK has to be used from the one thread that runs its main loop, and the interface's thread is
//! not it: GPUI does not use GTK. So the first web view starts a thread that opens the libraries,
//! initializes GTK and runs the loop, and everything that touches a widget is handed to it as a
//! job. Until the loop is up, jobs wait; if it never comes up, whoever asked is told why.

use std::ffi::c_int;
use std::sync::{Mutex, OnceLock};
use std::thread;

use futures::channel::mpsc::UnboundedSender;

use super::api::{self, Api, Ptr};
use crate::engine::{Event, Failure};

/// Work for the GTK thread.
pub(super) type Job = Box<dyn FnOnce(&'static Api) + Send>;

/// Where the GTK thread is.
enum Boot {
    /// Not asked for yet.
    Idle,
    /// Starting: what waits for it, and who is to be told if it fails.
    Starting {
        jobs: Vec<Job>,
        waiting: Vec<UnboundedSender<Event>>,
    },
    /// Running.
    Running(&'static Api),
    /// It did not start, and will not.
    Failed(Failure),
}

static BOOT: Mutex<Boot> = Mutex::new(Boot::Idle);

/// The libraries, once the thread is running; what a signal's callback reaches them by, since
/// GTK gives it no way to be handed anything but its own page.
static API: OnceLock<&'static Api> = OnceLock::new();

/// The libraries, when the GTK thread has started.
pub(super) fn api() -> Option<&'static Api> {
    API.get().copied()
}

/// Runs `job` on the GTK thread, starting the thread if it is not running yet and `notify` is
/// given. When GTK cannot be had, `notify` hears why and the job never runs; without it, the job
/// is dropped when there is no thread to run it, which is what a command to a page that never came
/// up amounts to.
pub(super) fn post(job: Job, notify: Option<&UnboundedSender<Event>>) {
    let mut boot = BOOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match &mut *boot {
        Boot::Running(api) => dispatch(api, job),
        Boot::Failed(failure) => {
            if let Some(events) = notify {
                let _ = events.unbounded_send(Event::Failed(failure.clone()));
            }
        }
        Boot::Starting { jobs, waiting } => {
            jobs.push(job);
            waiting.extend(notify.cloned());
        }
        Boot::Idle => {
            if let Some(events) = notify {
                *boot = Boot::Starting {
                    jobs: vec![job],
                    waiting: vec![events.clone()],
                };
                if let Err(err) = thread::Builder::new()
                    .name("webkitgtk".to_owned())
                    .spawn(run)
                {
                    fail(&mut boot, Failure::Other(err.to_string()));
                }
            }
        }
    }
}

/// Hands `job` to the main loop of the GTK thread.
fn dispatch(api: &'static Api, job: Job) {
    let data = Box::into_raw(Box::new((api, job)));
    // SAFETY: the loop calls `run_job` once with this pointer and frees it there; the priority is
    // the default one (0), so jobs run in the order they were handed over.
    unsafe {
        (api.idle_add)(0, run_job, data.cast(), None);
    }
}

/// Runs a job, from the main loop.
unsafe extern "C" fn run_job(data: Ptr) -> c_int {
    // SAFETY: `data` is the box `dispatch` made, which is handed to this function only once, since
    // the answer takes the source out of the loop.
    let (api, job) = *unsafe { Box::from_raw(data.cast::<(&'static Api, Job)>()) };
    job(api);
    0
}

fn fail(boot: &mut Boot, failure: Failure) {
    if let Boot::Starting { waiting, .. } = boot {
        for events in waiting.iter() {
            let _ = events.unbounded_send(Event::Failed(failure.clone()));
        }
    }
    *boot = Boot::Failed(failure);
}

/// The GTK thread: opens the libraries, starts GTK and the jobs that wait, and runs the loop.
fn run() {
    let started = api::load()
        .map_err(|detail| {
            tracing::warn!("web view: WebKitGTK is not available: {detail}");
            Failure::RuntimeMissing
        })
        .and_then(|api| init(api).map(|()| api));
    let mut boot = BOOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match started {
        Ok(api) => {
            let _ = API.set(api);
            if let Boot::Starting { jobs, .. } = std::mem::replace(&mut *boot, Boot::Running(api)) {
                // Handed over while the lock is held, so that a job posted now comes after them.
                for job in jobs {
                    dispatch(api, job);
                }
            }
            drop(boot);
            // SAFETY: GTK was initialized on this thread, which runs its loop for good.
            unsafe { (api.gtk_main)() };
        }
        Err(failure) => fail(&mut boot, failure),
    }
}

/// Starts GTK on this thread, on the display the session has: a Wayland one or an X11 one. The page
/// is drawn in a window that is never shown (see [`super`]), so it does not matter which; GTK
/// only needs a display to exist for its input, clipboard and fonts.
fn init(api: &'static Api) -> Result<(), Failure> {
    // The page is read back from memory, so the renderer is told to draw it there: its way of
    // sharing buffers with the compositor is for a window that is shown, and is not what a page that
    // is read as pixels is helped by. What the user set is left as it is.
    // SAFETY: the strings are terminated, and GLib copies them; no other thread reads the
    // environment yet.
    unsafe { (api.setenv)(c"WEBKIT_DISABLE_DMABUF_RENDERER".as_ptr(), c"1".as_ptr(), 0) };
    // SAFETY: this is the first call into GTK, from the thread that will run its loop; the
    // arguments are the ones the function takes, where null means no command line.
    let opened = unsafe { (api.gtk_init)(std::ptr::null_mut(), std::ptr::null_mut()) };
    if opened == 0 {
        return Err(Failure::Other(
            "GTK could not open the display of the session".to_owned(),
        ));
    }
    Ok(())
}
