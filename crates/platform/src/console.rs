//! Writing to the terminal a program was started from.
//!
//! A release build on Windows is a window application, which has no console of
//! its own: what it prints is lost. Commands that answer in text, such as
//! `vireo ext check`, call [`attach_parent`] first.

#![allow(unsafe_code)]

/// Connects the standard streams to the console of the program that started
/// this one, when it has one and they are not redirected already. Does nothing
/// outside Windows and in console builds, which have their own.
pub fn attach_parent() {
    #[cfg(windows)]
    windows::attach_parent();
}

#[cfg(windows)]
mod windows {
    use std::fs::OpenOptions;
    use std::os::windows::io::IntoRawHandle;

    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    };

    pub(super) fn attach_parent() {
        // Fails when there is no parent console or this program has one already.
        // SAFETY: plain system calls without pointers.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        for stream in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            connect(stream);
        }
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
