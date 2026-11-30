//! What running an extension costs, for the interface to show.
//!
//! [`Profile`] is the plain account: how many entries into the script, how long they took, how
//! much memory the VM holds. [`Activity`] is what the monitor of running extensions adds to it:
//! why the extension started, what it holds, what it did last second by second, the calls that
//! were slow and the errors it raised. [`FunctionCost`] breaks the calls down by the function
//! that was entered, while a capture runs.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::api::Timers;
use crate::ui::ViewRuntime;

/// How many seconds the history of call time reaches back.
pub const HISTORY_SECONDS: usize = 60;

/// How long a slow call counts towards the warning about an extension.
const SLOW_WINDOW: Duration = Duration::from_secs(60);

/// The most errors that are kept for the monitor.
const KEPT_ERRORS: usize = 5;

/// The most functions a capture tells apart; the calls of the rest are added up as one.
const MAX_FUNCTIONS: usize = 200;

/// A snapshot of one running extension's cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Profile {
    /// From starting the VM to the end of the main script.
    pub activation: Duration,
    /// Entries into the script after activation: commands and event handlers.
    pub calls: u64,
    /// Time spent in those entries, added up.
    pub total: Duration,
    /// The longest single entry.
    pub max: Duration,
    /// Memory the VM held after its last entry, in bytes.
    pub memory_bytes: usize,
}

impl Profile {
    /// The mean time of an entry; zero before the first.
    pub fn mean(&self) -> Duration {
        u32::try_from(self.calls)
            .ok()
            .filter(|calls| *calls > 0)
            .map_or(Duration::ZERO, |calls| self.total / calls)
    }
}

/// What a running extension holds on to: each of these lives until the script lets go of it or
/// the extension stops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Holdings {
    /// Language providers it registered.
    pub providers: u32,
    /// Views it draws.
    pub views: u32,
    /// Pages it fills in tabs of the editor area.
    pub pages: u32,
    /// Web pages of its own, in tabs or as the editor of a kind of file.
    pub web_pages: u32,
    /// Timers that are set.
    pub timers: u32,
    /// Terminals it started that have not ended.
    pub terminals: u32,
    /// File watches.
    pub watches: u32,
}

impl Holdings {
    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// An error a script raised, for the monitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentError {
    /// What went wrong, without a stack trace.
    pub message: String,
    /// How long ago.
    pub ago: Duration,
}

/// Everything the monitor shows of one running extension.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Activity {
    /// The cost so far.
    pub profile: Profile,
    /// What started it, such as `onCommand:acme.format` or `onStartup`.
    pub reason: String,
    /// What it holds.
    pub holds: Holdings,
    /// Calls that took longer than the slow threshold, since it started.
    pub slow_calls: u64,
    /// How many of those fell in the last minute.
    pub recent_slow: u32,
    /// The time spent in calls in each of the last [`HISTORY_SECONDS`] seconds, oldest first.
    pub history: Vec<Duration>,
    /// The latest errors, oldest first.
    pub errors: Vec<RecentError>,
}

/// The calls of one function while a capture ran.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FunctionCost {
    /// What was entered: a command, an event handler, a provider, a view.
    pub name: String,
    /// How many times.
    pub calls: u64,
    /// Time spent in it, added up.
    pub total: Duration,
    /// The longest entry.
    pub max: Duration,
}

/// Where the counts of what an extension holds are read from.
pub(crate) struct HoldSources {
    pub views: ViewRuntime,
    pub timers: Arc<Timers>,
    pub watches: Arc<Mutex<Vec<(u64, crate::api::Watch)>>>,
}

/// Written by the extension's thread, read from anywhere.
pub(crate) struct Profiler {
    activation_ns: AtomicU64,
    calls: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
    memory: AtomicUsize,
    terminals: AtomicU32,
    /// Whether a capture is running, so that a call need not lock to find out.
    capturing: AtomicBool,
    detail: Mutex<Detail>,
    sources: Mutex<Option<HoldSources>>,
}

/// The parts of the account that are not single numbers.
struct Detail {
    reason: String,
    started: Instant,
    /// Call time in nanoseconds for each second, indexed by the second modulo the length.
    buckets: [u64; HISTORY_SECONDS],
    /// The second since the start that the buckets were last moved to.
    second: u64,
    slow_total: u64,
    /// When the slow calls of the last minute happened.
    slow: VecDeque<Instant>,
    /// Whether the warning was given and the calls have not calmed down since.
    warned: bool,
    errors: VecDeque<(Instant, String)>,
    capture: Option<HashMap<String, FunctionCost>>,
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl Detail {
    /// Moves the buckets forward to `second`, clearing the ones that fall out of the minute.
    fn advance(&mut self, second: u64) {
        if second <= self.second {
            return;
        }
        let steps = (second - self.second).min(HISTORY_SECONDS as u64);
        for step in 1..=steps {
            let index =
                usize::try_from((self.second + step) % HISTORY_SECONDS as u64).unwrap_or_default();
            self.buckets[index] = 0;
        }
        self.second = second;
    }

    fn bucket(&self) -> usize {
        usize::try_from(self.second % HISTORY_SECONDS as u64).unwrap_or_default()
    }

    /// Forgets the slow calls that are older than the window.
    fn expire(&mut self, now: Instant) {
        while self
            .slow
            .front()
            .is_some_and(|at| now.duration_since(*at) > SLOW_WINDOW)
        {
            self.slow.pop_front();
        }
    }
}

impl Default for Profiler {
    fn default() -> Self {
        Self {
            activation_ns: AtomicU64::new(0),
            calls: AtomicU64::new(0),
            total_ns: AtomicU64::new(0),
            max_ns: AtomicU64::new(0),
            memory: AtomicUsize::new(0),
            terminals: AtomicU32::new(0),
            capturing: AtomicBool::new(false),
            detail: Mutex::new(Detail {
                reason: String::new(),
                started: Instant::now(),
                buckets: [0; HISTORY_SECONDS],
                second: 0,
                slow_total: 0,
                slow: VecDeque::new(),
                warned: false,
                errors: VecDeque::new(),
                capture: None,
            }),
            sources: Mutex::new(None),
        }
    }
}

impl Profiler {
    /// A profiler for an extension that starts now, because of `reason`.
    pub(crate) fn starting(reason: &str) -> Self {
        let profiler = Self::default();
        reason.clone_into(&mut profiler.detail().reason);
        profiler
    }

    fn detail(&self) -> MutexGuard<'_, Detail> {
        self.detail.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn activated(&self, took: Duration) {
        self.activation_ns.store(nanos(took), Ordering::Relaxed);
    }

    /// Tells where to read what the extension holds from, once its VM is built.
    pub(crate) fn hold_from(&self, sources: HoldSources) {
        *self.sources.lock().unwrap_or_else(PoisonError::into_inner) = Some(sources);
    }

    /// A terminal of the extension started, or ended.
    pub(crate) fn terminal(&self, started: bool) {
        if started {
            self.terminals.fetch_add(1, Ordering::Relaxed);
        } else {
            let _ = self
                .terminals
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                    count.checked_sub(1)
                });
        }
    }

    /// Counts one entry into the script that was `what` and took `took`. Returns the number of
    /// slow calls in the last minute when this one made it reach `limit` for the first time
    /// since things were calm: the extension is to be warned about.
    pub(crate) fn call(
        &self,
        what: &str,
        took: Duration,
        memory: usize,
        slow: (Duration, u32),
    ) -> Option<u32> {
        let nanos = nanos(took);
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.total_ns.fetch_add(nanos, Ordering::Relaxed);
        self.max_ns.fetch_max(nanos, Ordering::Relaxed);
        self.memory.store(memory, Ordering::Relaxed);

        let now = Instant::now();
        let mut detail = self.detail();
        let second = now.duration_since(detail.started).as_secs();
        detail.advance(second);
        let bucket = detail.bucket();
        detail.buckets[bucket] = detail.buckets[bucket].saturating_add(nanos);
        if self.capturing.load(Ordering::Relaxed) {
            Self::capture_call(&mut detail, what, took);
        }
        detail.expire(now);
        let (threshold, limit) = slow;
        if took >= threshold {
            detail.slow_total += 1;
            detail.slow.push_back(now);
        }
        let recent = u32::try_from(detail.slow.len()).unwrap_or(u32::MAX);
        if recent < limit {
            detail.warned = false;
            return None;
        }
        (!std::mem::replace(&mut detail.warned, true)).then_some(recent)
    }

    fn capture_call(detail: &mut Detail, what: &str, took: Duration) {
        let Some(costs) = detail.capture.as_mut() else {
            return;
        };
        let name = if costs.len() >= MAX_FUNCTIONS && !costs.contains_key(what) {
            "other"
        } else {
            what
        };
        let cost = costs
            .entry(name.to_owned())
            .or_insert_with(|| FunctionCost {
                name: name.to_owned(),
                ..FunctionCost::default()
            });
        cost.calls += 1;
        cost.total += took;
        cost.max = cost.max.max(took);
    }

    pub(crate) fn memory(&self, memory: usize) {
        self.memory.store(memory, Ordering::Relaxed);
    }

    /// Keeps `message` as the latest error.
    pub(crate) fn error(&self, message: &str) {
        let mut detail = self.detail();
        if detail.errors.len() == KEPT_ERRORS {
            detail.errors.pop_front();
        }
        detail
            .errors
            .push_back((Instant::now(), message.to_owned()));
    }

    /// Starts counting calls by the function that was entered, from nothing.
    pub(crate) fn begin_capture(&self) {
        self.detail().capture = Some(HashMap::new());
        self.capturing.store(true, Ordering::Relaxed);
    }

    /// Stops the capture and returns what it counted, the costliest function first.
    pub(crate) fn end_capture(&self) -> Vec<FunctionCost> {
        self.capturing.store(false, Ordering::Relaxed);
        let mut costs: Vec<FunctionCost> = self
            .detail()
            .capture
            .take()
            .map(|costs| costs.into_values().collect())
            .unwrap_or_default();
        costs.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.name.cmp(&b.name)));
        costs
    }

    pub(crate) fn read(&self) -> Profile {
        Profile {
            activation: Duration::from_nanos(self.activation_ns.load(Ordering::Relaxed)),
            calls: self.calls.load(Ordering::Relaxed),
            total: Duration::from_nanos(self.total_ns.load(Ordering::Relaxed)),
            max: Duration::from_nanos(self.max_ns.load(Ordering::Relaxed)),
            memory_bytes: self.memory.load(Ordering::Relaxed),
        }
    }

    /// Reads everything the monitor shows. `providers` is how many language providers the
    /// extension registered, which the host knows.
    pub(crate) fn activity(&self, providers: u32) -> Activity {
        let now = Instant::now();
        let mut detail = self.detail();
        let second = now.duration_since(detail.started).as_secs();
        detail.advance(second);
        detail.expire(now);
        let current = detail.bucket();
        let history = (1..=HISTORY_SECONDS)
            .map(|ahead| Duration::from_nanos(detail.buckets[(current + ahead) % HISTORY_SECONDS]))
            .collect();
        let activity = Activity {
            profile: self.read(),
            reason: detail.reason.clone(),
            holds: Holdings::default(),
            slow_calls: detail.slow_total,
            recent_slow: u32::try_from(detail.slow.len()).unwrap_or(u32::MAX),
            history,
            errors: detail
                .errors
                .iter()
                .map(|(at, message)| RecentError {
                    message: message.clone(),
                    ago: now.duration_since(*at),
                })
                .collect(),
        };
        drop(detail);
        Activity {
            holds: self.holdings(providers),
            ..activity
        }
    }

    fn holdings(&self, providers: u32) -> Holdings {
        let sources = self.sources.lock().unwrap_or_else(PoisonError::into_inner);
        let count = |length: usize| u32::try_from(length).unwrap_or(u32::MAX);
        let (views, pages, web_pages) = sources
            .as_ref()
            .map_or((0, 0, 0), |sources| sources.views.counts());
        Holdings {
            providers,
            views: count(views),
            pages: count(pages),
            web_pages: count(web_pages),
            timers: sources
                .as_ref()
                .map_or(0, |sources| count(sources.timers.count())),
            terminals: self.terminals.load(Ordering::Relaxed),
            watches: sources.as_ref().map_or(0, |sources| {
                count(
                    sources
                        .watches
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .len(),
                )
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLOW: (Duration, u32) = (Duration::from_millis(200), 3);

    fn ms(count: u64) -> Duration {
        Duration::from_millis(count)
    }

    #[test]
    fn the_mean_of_no_calls_is_nothing() {
        assert_eq!(Profile::default().mean(), Duration::ZERO);
        let profile = Profile {
            calls: 4,
            total: ms(100),
            ..Profile::default()
        };
        assert_eq!(profile.mean(), ms(25));
    }

    #[test]
    fn the_history_moves_on_with_the_seconds() {
        let profiler = Profiler::default();
        let mut detail = profiler.detail();
        detail.buckets[0] = 7;
        detail.advance(3);
        assert_eq!((detail.second, detail.buckets[0]), (3, 7));
        // A whole minute and more later nothing of it is left.
        detail.advance(3 + 61);
        assert_eq!(detail.buckets.iter().sum::<u64>(), 0);
        let bucket = detail.bucket();
        detail.buckets[bucket] = 5;
        detail.advance(3 + 62);
        assert_eq!(detail.buckets.iter().sum::<u64>(), 5);
    }

    #[test]
    fn a_warning_comes_once_when_slow_calls_pile_up() {
        let profiler = Profiler::default();
        let call = |took| profiler.call("a", took, 0, SLOW);
        assert_eq!(call(ms(10)), None);
        assert_eq!(call(ms(300)), None);
        assert_eq!(call(ms(300)), None);
        assert_eq!(call(ms(300)), Some(3));
        // Told once, not at every call that follows.
        assert_eq!(call(ms(300)), None);
        assert_eq!(profiler.activity(0).slow_calls, 4);
    }

    #[test]
    fn a_capture_counts_calls_by_function_and_ends_empty() {
        let profiler = Profiler::default();
        profiler.call("early", ms(1), 0, SLOW);
        profiler.begin_capture();
        profiler.call("save handler", ms(5), 0, SLOW);
        profiler.call("save handler", ms(9), 0, SLOW);
        profiler.call("command", ms(30), 0, SLOW);
        let costs = profiler.end_capture();
        assert_eq!(
            costs
                .iter()
                .map(|cost| (cost.name.as_str(), cost.calls, cost.total, cost.max))
                .collect::<Vec<_>>(),
            [
                ("command", 1, ms(30), ms(30)),
                ("save handler", 2, ms(14), ms(9))
            ]
        );
        profiler.call("late", ms(1), 0, SLOW);
        assert_eq!(profiler.end_capture().len(), 0);
    }

    #[test]
    fn only_the_latest_errors_are_kept() {
        let profiler = Profiler::default();
        for number in 0..8 {
            profiler.error(&format!("failure {number}"));
        }
        let errors = profiler.activity(0).errors;
        assert_eq!(errors.len(), KEPT_ERRORS);
        assert_eq!(errors[0].message, "failure 3");
        assert_eq!(errors[KEPT_ERRORS - 1].message, "failure 7");
    }

    #[test]
    fn terminals_that_end_are_not_counted() {
        let profiler = Profiler::default();
        profiler.terminal(true);
        profiler.terminal(true);
        profiler.terminal(false);
        profiler.terminal(false);
        profiler.terminal(false);
        assert_eq!(profiler.activity(2).holds.terminals, 0);
        assert_eq!(profiler.activity(2).holds.providers, 2);
    }
}
