//! Starting a program in the background on Windows.
//!
//! `std::process::Command` always lets the program inherit every handle of this process that can
//! be inherited, which includes the pipe or the file that a shell connected this process's output
//! to: `vireo . | more` would then wait for the whole session of an editor that holds the pipe
//! open. The program is started here with `CreateProcessW` and no inheritance instead.

#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CreateProcessW, DETACHED_PROCESS, PROCESS_INFORMATION, STARTUPINFOW,
};

pub(super) fn spawn_detached(program: &Path, args: &[OsString]) -> io::Result<()> {
    let mut line = Vec::new();
    push_argument(&mut line, program.as_os_str())?;
    for arg in args {
        line.push(u16::from(b' '));
        push_argument(&mut line, arg)?;
    }
    line.push(0);

    // SAFETY: the structures are plain data for which all zeros is valid, and the size is set.
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = u32::try_from(size_of::<STARTUPINFOW>()).unwrap_or_default();
    // SAFETY: as above.
    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `line` is a null-terminated, writable string that outlives the call, the other
    // pointers are null or point to the structures above, and nothing is inherited.
    let started = unsafe {
        CreateProcessW(
            ptr::null(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            ptr::null(),
            ptr::null(),
            &raw const startup,
            &raw mut process,
        )
    };
    if started == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: both handles were just opened for this process and are not used again.
    unsafe {
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}

/// Writes `arg` to `line` as one argument of a command line, which the program reads back as it
/// was given: in quotes when it has a space, a tab or nothing in it, with the quotes in it and the
/// backslashes before them escaped, as the C runtime and `CommandLineToArgvW` read them.
fn push_argument(line: &mut Vec<u16>, arg: &OsStr) -> io::Result<()> {
    const SPACE: u16 = b' ' as u16;
    const TAB: u16 = b'\t' as u16;
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;

    let units: Vec<u16> = arg.encode_wide().collect();
    if units.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "an argument has a null character in it",
        ));
    }
    let quoted = units.is_empty() || units.iter().any(|&unit| unit == SPACE || unit == TAB);
    if quoted {
        line.push(QUOTE);
    }
    let mut backslashes = 0;
    for unit in units {
        if unit == BACKSLASH {
            backslashes += 1;
        } else {
            if unit == QUOTE {
                // Every backslash before a quote is doubled, and the quote gets one of its own.
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = 0;
        }
        line.push(unit);
    }
    if quoted {
        // The closing quote must not be escaped by the backslashes before it.
        line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
        line.push(QUOTE);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(arg: &str) -> String {
        let mut line = Vec::new();
        push_argument(&mut line, OsStr::new(arg)).expect("an argument");
        String::from_utf16(&line).expect("text")
    }

    #[test]
    fn an_argument_is_quoted_only_when_it_has_to_be() {
        assert_eq!(quoted("notes.md"), "notes.md");
        assert_eq!(quoted("C:\\work\\"), "C:\\work\\");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted("my notes.md"), "\"my notes.md\"");
        assert_eq!(quoted("a\tb"), "\"a\tb\"");
    }

    #[test]
    fn quotes_and_the_backslashes_before_them_are_escaped() {
        assert_eq!(quoted("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quoted("a\\\"b"), "a\\\\\\\"b");
        // Backslashes at the end of a quoted argument must not escape the closing quote.
        assert_eq!(quoted("C:\\my dir\\"), "\"C:\\my dir\\\\\"");
    }

    #[test]
    fn an_argument_with_a_null_character_is_refused() {
        let mut line = Vec::new();
        let error = push_argument(&mut line, OsStr::new("a\0b")).expect_err("refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
}
