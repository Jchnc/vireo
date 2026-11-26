//! Running work behind the interface.
//!
//! Work that nobody waits for, such as reading every file of a folder to
//! index it, takes processor time and disk from the threads that draw the
//! window. Putting its threads behind the others makes the system give the
//! processor to the threads that draw first, and that is only needed while
//! somebody is working in the window: see [`attention`](crate::attention).

#![allow(unsafe_code)]

use std::time::Duration;

use crate::attention;

/// How long a thread pauses between two steps while the user works, which
/// leaves the processor to the window even where nothing else runs.
const BUSY_PAUSE: Duration = Duration::from_millis(1);

/// A thread of work behind the interface, which gives way while the user is
/// busy and goes at full speed otherwise.
///
/// While the user works its steps are separated by a short pause and the thread
/// runs behind the others, so that the system runs it only when no thread of
/// normal priority wants the processor; its reads of the disk keep their
/// priority, as the system's background mode, which lowers that too, made
/// indexing a large folder take minutes. Once the user stops, or leaves for
/// another program, the thread goes back to normal priority and does not
/// pause. Only the calling thread is affected: make one for each thread of the
/// work, on that thread, and call [`Yielding::pace`] between its steps. It does
/// nothing to the priority where the system has none, which is everywhere but
/// Windows.
#[derive(Debug, Default)]
pub struct Yielding {
    /// What the thread was last set for.
    behind: Option<bool>,
}

impl Yielding {
    /// A thread that has not been set yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the thread for what the user is doing now, and pauses it when they
    /// are working. Cheap enough to call before every file.
    pub fn pace(&mut self) {
        let busy = attention::busy();
        if self.behind != Some(busy) {
            set_current_thread_behind(busy);
            self.behind = Some(busy);
        }
        if busy {
            std::thread::sleep(BUSY_PAUSE);
        }
    }
}

/// Puts the calling thread behind the others, or back to normal priority.
fn set_current_thread_behind(behind: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST, THREAD_PRIORITY_NORMAL,
        };
        let priority = if behind {
            THREAD_PRIORITY_LOWEST
        } else {
            THREAD_PRIORITY_NORMAL
        };
        // SAFETY: both functions take the pseudo handle of the calling thread, which needs no
        // closing, and no pointers; a refusal leaves the thread as it was.
        unsafe {
            SetThreadPriority(GetCurrentThread(), priority);
        }
    }
    #[cfg(not(windows))]
    let _ = behind;
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_thread_can_go_behind_the_others_and_back_and_go_on_working() {
        let sum = std::thread::spawn(|| {
            let mut yielding = Yielding::new();
            attention::note_input();
            yielding.pace();
            assert_eq!(yielding.behind, Some(true));
            let sum = (1..=100_u32).sum::<u32>();
            yielding.pace();
            sum
        })
        .join()
        .expect("the thread finishes");
        assert_eq!(sum, 5050);
    }
}
