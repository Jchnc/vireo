//! `vireo.set_timeout`, `vireo.set_interval` and `vireo.cancel_timer`.
//!
//! One thread per extension keeps the clock, and only once the script sets its first timer; it
//! sleeps until the next one is due and then queues a job for the script's own thread, so a
//! timer never runs script code anywhere else and costs nothing while it waits.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use mlua::{Error, Function, Lua, Result, Table};

use super::Env;
use crate::worker::Job;

/// Most timers one extension has at once.
const MAX_TIMERS: usize = 256;

/// The shortest time between two runs of an interval.
const MIN_INTERVAL: Duration = Duration::from_millis(50);

/// The longest a timer may be set for: a day.
const MAX_DELAY: Duration = Duration::from_hours(24);

struct Live {
    every: Option<Duration>,
    /// Whether the last run of the interval has not been taken yet; the next one is skipped
    /// until it has, so a script that is busy is not flooded.
    queued: bool,
}

#[derive(Default)]
struct State {
    due: BinaryHeap<Reverse<(Instant, u64)>>,
    live: HashMap<u64, Live>,
    started: bool,
    closed: bool,
}

/// The timers of one extension.
pub(crate) struct Timers {
    state: Mutex<State>,
    wake: Condvar,
    jobs: Sender<Job>,
}

impl Timers {
    pub(crate) fn new(jobs: Sender<Job>) -> Self {
        Self {
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            jobs,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets timer `id` to fire after `delay`, and again every `every` when given. `this` is the
    /// handle the thread that keeps the clock holds.
    fn set(
        this: &std::sync::Arc<Self>,
        id: u64,
        delay: Duration,
        every: Option<Duration>,
    ) -> Result<()> {
        let mut state = this.lock();
        if state.live.len() >= MAX_TIMERS {
            return Err(Error::runtime(format!(
                "an extension can have {MAX_TIMERS} timers at once"
            )));
        }
        if !state.started {
            let clock = std::sync::Arc::clone(this);
            thread::Builder::new()
                .name("ext-timers".to_owned())
                .spawn(move || clock.keep_time())
                .map_err(Error::external)?;
            state.started = true;
        }
        state.live.insert(
            id,
            Live {
                every,
                queued: false,
            },
        );
        state.due.push(Reverse((Instant::now() + delay, id)));
        drop(state);
        this.wake.notify_all();
        Ok(())
    }

    /// How many timers are set.
    pub(crate) fn count(&self) -> usize {
        self.lock().live.len()
    }

    /// Stops timer `id`; one that fired and waits for the script is dropped there.
    fn cancel(&self, id: u64) {
        self.lock().live.remove(&id);
    }

    /// The script took the job of the interval `id`, so its next run may be queued.
    pub(crate) fn taken(&self, id: u64) {
        if let Some(live) = self.lock().live.get_mut(&id) {
            live.queued = false;
        }
    }

    /// Ends the thread that keeps the clock; the extension is stopping.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.wake.notify_all();
    }

    fn keep_time(&self) {
        let mut state = self.lock();
        loop {
            if state.closed {
                return;
            }
            let Some(&Reverse((at, id))) = state.due.peek() else {
                state = self
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            let now = Instant::now();
            if at > now {
                state = self
                    .wake
                    .wait_timeout(state, at - now)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
                continue;
            }
            state.due.pop();
            let Some(live) = state.live.get_mut(&id) else {
                continue;
            };
            let repeat = live.every;
            let skip = repeat.is_some() && live.queued;
            match repeat {
                Some(every) => {
                    live.queued = true;
                    state.due.push(Reverse((now + every, id)));
                }
                None => {
                    state.live.remove(&id);
                }
            }
            if !skip
                && self
                    .jobs
                    .send(Job::Timer {
                        id,
                        repeat: repeat.is_some(),
                    })
                    .is_err()
            {
                return;
            }
        }
    }
}

/// Milliseconds a script wrote, as a time within what a timer may be set for.
fn duration_of(ms: f64, what: &str) -> Result<Duration> {
    if !ms.is_finite() || ms < 0.0 {
        return Err(Error::runtime(format!(
            "{what} needs a number of milliseconds that is not negative"
        )));
    }
    Ok(Duration::from_secs_f64(ms / 1000.0).min(MAX_DELAY))
}

/// Adds the three functions to `vireo`.
pub(super) fn install(
    lua: &Lua,
    env: &Env,
    timers: &std::sync::Arc<Timers>,
    vireo: &Table,
) -> Result<()> {
    let timeout = {
        let (env, timers) = (env.clone(), std::sync::Arc::clone(timers));
        lua.create_function(move |_, (ms, callback): (f64, Function)| {
            let delay = duration_of(ms, "`set_timeout`")?;
            let id = env.listen(callback)?;
            Timers::set(&timers, id, delay, None).inspect_err(|_| {
                let _ = env.forget(id);
            })?;
            Ok(id)
        })?
    };
    let interval = {
        let (env, timers) = (env.clone(), std::sync::Arc::clone(timers));
        lua.create_function(move |_, (ms, callback): (f64, Function)| {
            let every = duration_of(ms, "`set_interval`")?;
            if every < MIN_INTERVAL {
                return Err(Error::runtime(format!(
                    "an interval is at least {} ms",
                    MIN_INTERVAL.as_millis()
                )));
            }
            let id = env.listen(callback)?;
            Timers::set(&timers, id, every, Some(every)).inspect_err(|_| {
                let _ = env.forget(id);
            })?;
            Ok(id)
        })?
    };
    let cancel = {
        let (env, timers) = (env.clone(), std::sync::Arc::clone(timers));
        lua.create_function(move |_, id: u64| {
            timers.cancel(id);
            env.forget(id)
        })?
    };
    vireo.set("set_timeout", timeout)?;
    vireo.set("set_interval", interval)?;
    vireo.set("cancel_timer", cancel)?;
    Ok(())
}
