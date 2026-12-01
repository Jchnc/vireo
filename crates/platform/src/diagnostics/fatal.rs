//! The ends of a Windows process that no panic hook sees: a stack overflow (which Rust turns into
//! an abort after a message nobody reads in a window application), an access violation or other
//! error that nothing handled, and the closing of the console of a build that has one.
//!
//! The handlers run in a process that may be damaged, on a stack that may be nearly gone. They
//! allocate nothing: a line is formatted into a buffer on the stack and written with one call to
//! a file that was opened beforehand.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::fmt::{self, Write as _};
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::Path;
use std::ptr;
use std::sync::OnceLock;
use std::time::SystemTime;

use windows_sys::Win32::Foundation::{
    EXCEPTION_ACCESS_VIOLATION, EXCEPTION_ILLEGAL_INSTRUCTION, EXCEPTION_IN_PAGE_ERROR,
    EXCEPTION_INT_DIVIDE_BY_ZERO, EXCEPTION_PRIV_INSTRUCTION, EXCEPTION_STACK_OVERFLOW, HMODULE,
};
use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_POINTERS, RtlCaptureStackBackTrace,
    SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};

/// What a handler answers to let the next one, and in the end the system, deal with the error.
const CONTINUE_SEARCH: i32 = 0;
/// The most frames of the stack that are written.
const MAX_FRAMES: u32 = 24;
/// The most characters of the file name of a program that are read.
const NAME_UNITS: u32 = 260;
/// The most one entry of the log takes.
const ENTRY_BYTES: usize = 2048;

/// The crash log, open for appending, which the handlers write to.
static LOG: OnceLock<File> = OnceLock::new();

/// Opens `log` and puts the handlers in place. Does nothing when they are in place already.
pub(super) fn install(log: &Path) {
    if let Some(dir) = log.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let Ok(file) = OpenOptions::new().create(true).append(true).open(log) else {
        return;
    };
    if LOG.set(file).is_err() {
        return;
    }
    // SAFETY: the handlers have the signatures the system calls them with and never unwind.
    unsafe {
        // First in line, because the standard library's handler for a stack overflow ends the
        // process before one that comes after it is asked.
        AddVectoredExceptionHandler(1, Some(on_vectored_exception));
        SetUnhandledExceptionFilter(Some(on_unhandled_exception));
        SetConsoleCtrlHandler(Some(on_console_event), 1);
    }
}

/// Hears of every exception first, and keeps the one that no program survives.
unsafe extern "system" fn on_vectored_exception(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes a valid pointer, which `describe` checks for null parts.
    if let Some(code) = unsafe { code_of(info) }
        && code == EXCEPTION_STACK_OVERFLOW
    {
        // SAFETY: as above.
        unsafe { record("stack overflow", info) };
    }
    CONTINUE_SEARCH
}

/// Hears of the exceptions that nothing handled, which end the process.
unsafe extern "system" fn on_unhandled_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: the system passes a valid pointer, which `record` checks for null parts.
    unsafe { record("unhandled error", info) };
    CONTINUE_SEARCH
}

/// Hears of the console being closed, or Windows logging off or shutting down, which end a
/// program that has a console.
unsafe extern "system" fn on_console_event(kind: u32) -> i32 {
    let name = match kind {
        0 => "Ctrl+C",
        1 => "Ctrl+Break",
        2 => "the console was closed",
        5 => "the user logged off",
        6 => "Windows is shutting down",
        _ => "a console event",
    };
    let mut entry = Entry::begin();
    let _ = writeln!(entry, "console event {kind}: {name}");
    entry.finish();
    CONTINUE_SEARCH
}

/// The code of the exception `info` describes.
///
/// # Safety
/// `info` is null or points to what the system passed to a handler.
unsafe fn code_of(info: *const EXCEPTION_POINTERS) -> Option<i32> {
    // SAFETY: by the contract of this function.
    let record = unsafe { info.as_ref()?.ExceptionRecord.as_ref()? };
    Some(record.ExceptionCode)
}

/// Writes the exception `info` describes, and the stack it happened on.
///
/// # Safety
/// `info` is null or points to what the system passed to a handler.
unsafe fn record(what: &str, info: *const EXCEPTION_POINTERS) {
    // SAFETY: by the contract of this function.
    let Some(exception) = (unsafe { info.as_ref().and_then(|info| info.ExceptionRecord.as_ref()) })
    else {
        return;
    };
    let code = exception.ExceptionCode;
    let mut entry = Entry::begin();
    let _ = write!(entry, "{what} ({}, code {code:#010x}) at ", code_name(code));
    entry.address(exception.ExceptionAddress);
    let _ = writeln!(entry, " on thread {}", unsafe { GetCurrentThreadId() });
    let mut frames = [ptr::null_mut::<c_void>(); MAX_FRAMES as usize];
    // SAFETY: the buffer holds as many frames as it is told.
    let found =
        unsafe { RtlCaptureStackBackTrace(0, MAX_FRAMES, frames.as_mut_ptr(), ptr::null_mut()) };
    for frame in frames.iter().take(usize::from(found)) {
        let _ = write!(entry, "  ");
        entry.address(*frame);
        let _ = writeln!(entry);
    }
    entry.finish();
}

/// What Windows calls an error, for the ones that end programs.
fn code_name(code: i32) -> &'static str {
    match code {
        EXCEPTION_ACCESS_VIOLATION => "access violation",
        EXCEPTION_STACK_OVERFLOW => "stack overflow",
        EXCEPTION_ILLEGAL_INSTRUCTION => "illegal instruction",
        EXCEPTION_PRIV_INSTRUCTION => "privileged instruction",
        EXCEPTION_INT_DIVIDE_BY_ZERO => "integer division by zero",
        EXCEPTION_IN_PAGE_ERROR => "page could not be read",
        _ => "other",
    }
}

/// One entry of the log, built on the stack and written when it is finished.
struct Entry {
    bytes: [u8; ENTRY_BYTES],
    length: usize,
}

impl Entry {
    /// An entry that starts with the heading every entry of the log has.
    fn begin() -> Self {
        let mut entry = Self {
            bytes: [0; ENTRY_BYTES],
            length: 0,
        };
        let _ = write!(entry, "== ");
        let _ = super::write_timestamp(&mut entry, SystemTime::now());
        // SAFETY: a plain system call.
        let _ = writeln!(entry, " pid={}", unsafe { GetCurrentProcessId() });
        entry
    }

    /// Writes `address` as the file of the program that holds it and how far into it it is.
    fn address(&mut self, address: *mut c_void) {
        let mut module: HMODULE = ptr::null_mut();
        let flags =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        // SAFETY: with the address flag the "name" is an address, and `module` is written to.
        let known = unsafe { GetModuleHandleExW(flags, address.cast(), &raw mut module) } != 0;
        if !known {
            let _ = write!(self, "{address:p}");
            return;
        }
        let mut name = [0_u16; NAME_UNITS as usize];
        // SAFETY: the buffer holds as many characters as it is told.
        let length = unsafe { GetModuleFileNameW(module, name.as_mut_ptr(), NAME_UNITS) };
        let name = &name[..length as usize];
        let file = name
            .iter()
            .rposition(|unit| *unit == u16::from(b'\\'))
            .map_or(name, |slash| &name[slash + 1..]);
        for unit in char::decode_utf16(file.iter().copied()) {
            let _ = self.write_char(unit.unwrap_or('?'));
        }
        let offset = address as usize - module as usize;
        let _ = write!(self, "+{offset:#x}");
    }

    /// Ends the entry with a blank line and writes it.
    fn finish(mut self) {
        let _ = writeln!(self);
        if let Some(log) = LOG.get() {
            let mut log: &File = log;
            let _ = log.write_all(&self.bytes[..self.length]);
        }
    }
}

impl fmt::Write for Entry {
    /// Keeps what fits: an entry that is too long loses its end, not the process.
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = self.bytes.len() - self.length;
        let take = text.len().min(room);
        let take = (0..=take)
            .rev()
            .find(|at| text.is_char_boundary(*at))
            .unwrap_or(0);
        self.bytes[self.length..self.length + take].copy_from_slice(&text.as_bytes()[..take]);
        self.length += take;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use windows_sys::Win32::System::Diagnostics::Debug::{SEM_NOGPFAULTERRORBOX, SetErrorMode};

    use super::*;

    /// Names the crash log, and with it the child process that crashes on purpose.
    const CHILD: &str = "VIREO_CRASH_TEST_LOG";

    /// Runs the test `name` again as a process that ends badly, and returns what it left in the
    /// crash log.
    fn crash_of(name: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("crash.log");
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(CHILD, &log)
            .status()
            .unwrap();
        assert!(!status.success(), "the child was meant to crash");
        fs::read_to_string(log).unwrap_or_default()
    }

    /// In the child: installs the handlers and tells whether this is one, without a dialog.
    fn is_the_child() -> bool {
        let Some(log) = std::env::var_os(CHILD) else {
            return false;
        };
        // SAFETY: a plain system call; it keeps the system's crash dialog from opening.
        unsafe { SetErrorMode(SEM_NOGPFAULTERRORBOX) };
        install(Path::new(&log));
        true
    }

    #[expect(unconditional_recursion, reason = "the stack is to overflow")]
    fn overflow(depth: u64) -> u64 {
        let pad = [u8::try_from(depth % 256).unwrap_or(0); 256];
        std::hint::black_box(&pad);
        overflow(depth + 1) + u64::from(pad[0])
    }

    #[test]
    fn a_stack_overflow_is_written_to_the_crash_log() {
        if is_the_child() {
            overflow(0);
            return;
        }
        let log =
            crash_of("diagnostics::fatal::tests::a_stack_overflow_is_written_to_the_crash_log");
        assert!(log.contains("stack overflow"), "{log}");
        assert!(log.contains("pid="), "{log}");
        assert!(log.lines().any(|line| line.starts_with("  ")), "{log}");
    }

    #[test]
    fn an_access_violation_is_written_to_the_crash_log() {
        if is_the_child() {
            // SAFETY: none: the write to the first page is the error this test is about.
            unsafe { ptr::null_mut::<u8>().write_volatile(1) };
            return;
        }
        let log =
            crash_of("diagnostics::fatal::tests::an_access_violation_is_written_to_the_crash_log");
        assert!(log.contains("access violation"), "{log}");
    }
}
