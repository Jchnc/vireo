//! What running an extension costs, for the interface to show.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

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

/// Written by the extension's thread, read from anywhere.
#[derive(Default)]
pub(crate) struct Profiler {
    activation_ns: AtomicU64,
    calls: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
    memory: AtomicUsize,
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl Profiler {
    pub(crate) fn activated(&self, took: Duration) {
        self.activation_ns.store(nanos(took), Ordering::Relaxed);
    }

    pub(crate) fn call(&self, took: Duration, memory: usize) {
        let took = nanos(took);
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.total_ns.fetch_add(took, Ordering::Relaxed);
        self.max_ns.fetch_max(took, Ordering::Relaxed);
        self.memory.store(memory, Ordering::Relaxed);
    }

    pub(crate) fn memory(&self, memory: usize) {
        self.memory.store(memory, Ordering::Relaxed);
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
}
