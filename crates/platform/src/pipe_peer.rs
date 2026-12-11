//! Who runs the other end of a named pipe.
//!
//! Any user of a Windows machine may create a pipe under a name that another user can work out.
//! A launch that hands its request to such a pipe would tell that user which folders and
//! addresses it opens, so it first looks at who the server is.

#![allow(unsafe_code)]

use std::io;
use std::os::windows::io::AsRawHandle;
use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, PSID, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// A handle that is closed when it goes out of scope.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by the system to this value alone and is closed once.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Whether the process that serves `pipe` runs as the person who runs this one.
///
/// A process that cannot be looked at, such as one of another user, is not theirs.
///
/// # Errors
/// Fails when the server of the pipe, or the user it runs as, cannot be found out.
pub(crate) fn served_by_me(pipe: &impl AsRawHandle) -> io::Result<bool> {
    let mut server = 0_u32;
    // SAFETY: the handle of `pipe` stays open for the call, and `server` is where its answer goes.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &raw mut server) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: no pointers; the handle that comes back is owned by `process` from here on.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    let process = Owned(process);
    let theirs = user_of(process.0)?;
    // SAFETY: the pseudo handle of this process needs no closing and no pointers.
    let mine = user_of(unsafe { GetCurrentProcess() })?;
    // SAFETY: both buffers hold a `TOKEN_USER` that the system filled in, and stay alive here.
    Ok(unsafe { EqualSid(sid(&theirs), sid(&mine)) } != 0)
}

/// The `TOKEN_USER` of the user that `process` runs as. It is kept in words, which is what the
/// structure needs to be read from it.
fn user_of(process: HANDLE) -> io::Result<Vec<u64>> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: `process` is a handle with the right to query it, and `token` is where one goes.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Owned(token);
    let mut length = 0_u32;
    // SAFETY: asking how long the answer is takes no buffer; it fails by design and sets `length`.
    unsafe {
        GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &raw mut length);
    }
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0_u64; (length as usize).div_ceil(size_of::<u64>())];
    // SAFETY: the buffer is at least `length` bytes long and suitably aligned.
    let read = unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            length,
            &raw mut length,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

/// The identifier of the user in a buffer made by [`user_of`].
fn sid(buffer: &[u64]) -> PSID {
    // SAFETY: the buffer holds a `TOKEN_USER`, which refers to the identifier inside the buffer.
    unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid }
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;

    use tokio::net::windows::named_pipe::ServerOptions;

    use super::*;

    #[test]
    fn a_pipe_served_by_this_process_is_served_by_me() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let _guard = runtime.enter();
        let name = format!(r"\\.\pipe\vireo-peer-test-{}", std::process::id());
        let _server = ServerOptions::new().create(&name).expect("a pipe");
        let client = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .expect("the pipe opens");
        assert!(served_by_me(&client).expect("the server is found"));
    }

    #[test]
    fn a_file_that_is_no_pipe_has_no_server() {
        let file = tempfile::tempfile().expect("a file");
        assert!(served_by_me(&file).is_err());
    }
}
