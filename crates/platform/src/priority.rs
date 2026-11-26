//! Running work behind the interface.
//!
//! Work that nobody waits for, such as reading every file of a folder to
//! index it, takes processor time and disk from the threads that draw the
//! window. Putting its threads behind the others makes the system give the
//! processor to the threads that draw first.

#![allow(unsafe_code)]

/// Puts the calling thread behind the others until it ends: the system runs it
/// only when no thread of normal priority wants the processor. Its reads of the
/// disk keep their priority, as the system's background mode, which lowers that
/// too, made indexing a large folder take minutes.
///
/// Only the calling thread is affected, and nothing is undone for one that is
/// reused; call it at the start of a thread made for the work. It does nothing
/// where the system has no such priority, which is everywhere but Windows.
pub fn lower_current_thread() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST,
        };
        // SAFETY: both functions take the pseudo handle of the calling thread, which needs no
        // closing, and no pointers; a refusal leaves the thread as it was.
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_thread_can_go_behind_the_others_and_go_on_working() {
        let sum = std::thread::spawn(|| {
            lower_current_thread();
            (1..=100_u32).sum::<u32>()
        })
        .join()
        .expect("the thread finishes");
        assert_eq!(sum, 5050);
    }
}
