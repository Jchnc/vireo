//! What this process costs the machine: the memory it holds and the processor time it has used.
//!
//! The performance budgets (idle memory, idle processor) are read here by the run that measures
//! them, so that the figure is the operating system's own, the one a task manager shows, and not
//! an estimate from inside.

#![allow(unsafe_code)]

use std::time::Duration;

/// A reading of this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// Memory of the process that is in RAM now: the working set on Windows, the resident set
    /// elsewhere. Pages shared with other processes (the program's own file, system libraries,
    /// the graphics driver) count.
    pub resident_bytes: u64,
    /// Memory only this process holds, which a task manager lists as the process's memory: the
    /// private bytes on Windows, the anonymous resident pages elsewhere.
    pub private_bytes: u64,
    /// Processor time the process has used since it started, in user and kernel mode, all
    /// threads together.
    pub cpu_time: Duration,
}

impl Usage {
    /// The share of one processor core that went to the process between `earlier` and `self`,
    /// over `elapsed`: 0.5 is half a core, 2.0 two cores kept busy. Zero when no time passed.
    pub fn cpu_share_since(&self, earlier: &Usage, elapsed: Duration) -> f64 {
        if elapsed.is_zero() {
            return 0.0;
        }
        let used = self.cpu_time.saturating_sub(earlier.cpu_time);
        used.as_secs_f64() / elapsed.as_secs_f64()
    }
}

/// Reads this process's memory and processor time. `None` where the system cannot say.
pub fn current() -> Option<Usage> {
    read()
}

#[cfg(windows)]
fn read() -> Option<Usage> {
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    // SAFETY: the pseudo handle of the current process needs no closing, and every structure
    // passed is a zeroed one of the size the function is told.
    unsafe {
        let process = GetCurrentProcess();
        let mut memory: PROCESS_MEMORY_COUNTERS_EX = zeroed();
        let size = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).ok()?;
        memory.cb = size;
        let counters = std::ptr::from_mut(&mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
        if GetProcessMemoryInfo(process, counters, size) == 0 {
            return None;
        }
        let (mut created, mut exited, mut kernel, mut user): (FILETIME, _, _, _) =
            (zeroed(), zeroed(), zeroed(), zeroed());
        if GetProcessTimes(
            process,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        ) == 0
        {
            return None;
        }
        Some(Usage {
            resident_bytes: memory.WorkingSetSize as u64,
            private_bytes: memory.PrivateUsage as u64,
            cpu_time: file_time(kernel) + file_time(user),
        })
    }
}

/// The length of time a `FILETIME` holds, in hundreds of nanoseconds.
#[cfg(windows)]
fn file_time(time: windows_sys::Win32::Foundation::FILETIME) -> Duration {
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Duration::from_nanos(ticks.saturating_mul(100))
}

#[cfg(target_os = "linux")]
fn read() -> Option<Usage> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    Some(Usage {
        resident_bytes: status_kib(&status, "VmRSS:")? * 1024,
        private_bytes: status_kib(&status, "RssAnon:")? * 1024,
        cpu_time: stat_cpu_time(&stat)?,
    })
}

/// The number of kibibytes on the line of `/proc/self/status` that starts with `key`.
#[cfg(target_os = "linux")]
fn status_kib(status: &str, key: &str) -> Option<u64> {
    let line = status.lines().find_map(|line| line.strip_prefix(key))?;
    line.split_whitespace().next()?.parse().ok()
}

/// User and kernel time from `/proc/self/stat`, whose fields come after the program's name in
/// parentheses, which can hold spaces and parentheses itself, and are counted in clock ticks of
/// a hundredth of a second on every Linux system Vireo runs on.
#[cfg(target_os = "linux")]
fn stat_cpu_time(stat: &str) -> Option<Duration> {
    let after_name = stat.get(stat.rfind(')')? + 1..)?;
    let mut fields = after_name.split_whitespace();
    // The state is the first field; `utime` and `stime` are the 12th and 13th after it.
    let user: u64 = fields.nth(11)?.parse().ok()?;
    let kernel: u64 = fields.next()?.parse().ok()?;
    Some(Duration::from_millis((user + kernel) * 10))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn read() -> Option<Usage> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_process_holds_memory_and_has_used_time() {
        let Some(usage) = current() else {
            // A system with no way to say, which is allowed.
            return;
        };
        assert!(usage.resident_bytes > 1 << 20, "{usage:?}");
        assert!(usage.private_bytes > 0, "{usage:?}");
        assert!(usage.private_bytes <= usage.resident_bytes + (usage.resident_bytes >> 1));
    }

    #[test]
    fn busy_work_shows_as_processor_time() {
        // The time is the whole process's, which other tests share and which a busy machine can
        // leave waiting, so the work runs until it shows rather than for a fixed while.
        let Some(before) = current() else { return };
        let started = std::time::Instant::now();
        let mut sum = 0_u64;
        let mut after = before;
        while after.cpu_time < before.cpu_time + Duration::from_millis(50)
            && started.elapsed() < Duration::from_secs(10)
        {
            for _ in 0..100_000 {
                sum = std::hint::black_box(sum.wrapping_add(1));
            }
            after = current().expect("it was readable a moment ago");
        }
        assert!(
            after.cpu_time >= before.cpu_time + Duration::from_millis(50),
            "{before:?} {after:?}"
        );
        assert!(after.cpu_share_since(&before, started.elapsed()) > 0.0);
    }

    #[test]
    fn the_share_of_a_core_is_time_used_over_time_passed() {
        let at = |millis| Usage {
            resident_bytes: 0,
            private_bytes: 0,
            cpu_time: Duration::from_millis(millis),
        };
        let share = at(1500).cpu_share_since(&at(500), Duration::from_secs(2));
        assert!((share - 0.5).abs() < 1e-9, "{share}");
        assert!(at(5).cpu_share_since(&at(9), Duration::from_secs(1)).abs() < 1e-9);
        assert!(at(5).cpu_share_since(&at(1), Duration::ZERO).abs() < 1e-9);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_stat_line_of_a_program_with_odd_characters_in_its_name_is_read() {
        let stat = "42 (my (odd) prog) S 1 42 42 0 -1 4194560 100 0 0 0 150 50 0 0 20 0 1 0";
        assert_eq!(stat_cpu_time(stat), Some(Duration::from_millis(2000)));
        let status = "Name:\tvireo\nVmRSS:\t  2048 kB\nRssAnon:\t 1024 kB\n";
        assert_eq!(status_kib(status, "VmRSS:"), Some(2048));
        assert_eq!(status_kib(status, "RssAnon:"), Some(1024));
        assert_eq!(status_kib(status, "VmSwap:"), None);
    }
}
