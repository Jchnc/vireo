//! Writing to the terminal a program was started from.
//!
//! A release build on Windows is a window application, which has no console of
//! its own: what it prints is lost. Commands that answer in text, such as
//! `vireo ext check`, call [`attach_parent`] first. The `vireo` command of the installer is a
//! console program that runs it for them, and stays out of the way of Ctrl+C with
//! [`leave_interrupts_to_children`].

#![allow(unsafe_code)]

/// Connects the standard streams to the console of the program that started
/// this one, when it has one and they are not redirected already. Does nothing
/// outside Windows and in console builds, which have their own.
pub fn attach_parent() {
    #[cfg(windows)]
    windows::attach_parent();
}

/// Keeps Ctrl+C and Ctrl+Break from ending this process, for a program that only waits for the
/// one it started: that one gets the keys too, since it shares the console, and ends on its own
/// time, with the exit code that this process then hands on. Without it the shell would show its
/// prompt while the program it ran is still writing. Does nothing outside Windows, where a
/// terminal sends the keys to the program that was started last and a shell waits for it.
pub fn leave_interrupts_to_children() {
    #[cfg(windows)]
    windows::leave_interrupts_to_children();
}

#[cfg(windows)]
mod windows {
    use std::fs::OpenOptions;
    use std::os::windows::io::IntoRawHandle;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, CTRL_BREAK_EVENT, CTRL_C_EVENT, GetStdHandle,
        STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler, SetStdHandle,
    };
    use windows_sys::core::BOOL;

    pub(super) fn attach_parent() {
        // Fails when there is no parent console or this program has one already.
        // SAFETY: plain system calls without pointers.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        for stream in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            connect(stream);
        }
    }

    /// Answers the keys that interrupt, which says they are handled, and leaves the other events
    /// of the console, a closing window and a logoff, to the system.
    unsafe extern "system" fn ignore_interrupts(event: u32) -> BOOL {
        BOOL::from(event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT)
    }

    pub(super) fn leave_interrupts_to_children() {
        // A handler of the process is not passed on to the programs it starts, as the setting
        // that ignores the keys altogether would be.
        // SAFETY: the handler is a function that lasts as long as the process.
        let _ = unsafe { SetConsoleCtrlHandler(Some(ignore_interrupts), 1) };
    }

    /// Points `stream` at the console when nothing, such as a file or a pipe the
    /// shell redirected it to, is there.
    fn connect(stream: STD_HANDLE) {
        // SAFETY: plain system call without pointers.
        let current = unsafe { GetStdHandle(stream) };
        if !current.is_null() && current != INVALID_HANDLE_VALUE {
            return;
        }
        if let Ok(console) = OpenOptions::new().write(true).open("CONOUT$") {
            // The handle stays open for the life of the process.
            // SAFETY: the handle is valid and is handed over to the process.
            let _ = unsafe { SetStdHandle(stream, console.into_raw_handle()) };
        }
    }
}
