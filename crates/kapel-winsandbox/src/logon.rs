//! The start of a runner as another local user without a window, and the handle to wait for it (R-077, R-133).

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null;
use std::time::Duration;

use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessWithLogonW, GetExitCodeProcess, INFINITE,
    PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
};

use crate::cmdline::environment_block;
use crate::secret::Password;
use crate::spawn::{Outcome, wide};

/// The exit code given to a runner that is terminated here.
const TERMINATED: u32 = 1;
/// How long a terminated runner may take to be gone, in milliseconds.
const DRAIN_MILLIS: u32 = 10_000;

/// What a runner is started with.
pub struct Logon<'a> {
    /// The name of a local account.
    pub user: &'a str,
    /// The password of that account.
    pub password: &'a Password,
    /// The whole command line, quoted as `cmdline::command_line` does it.
    pub command_line: &'a str,
    /// The whole environment, pairs of name and value; Windows refuses this start with an empty one.
    pub environment: &'a [(&'a str, &'a str)],
    /// The working folder.
    pub folder: &'a Path,
}

/// A started runner. Drop closes the handle and leaves the process as it is.
pub struct Runner(OwnedHandle);

/// Starts a process as the local user of `logon`, without loading a profile and without a console window. Error
/// dialogs of this process are off during the call. An error carries no password.
pub fn start(logon: &Logon) -> io::Result<Runner> {
    let user = wide(logon.user.encode_utf16())?;
    let local_domain = wide(".".encode_utf16())?;
    let mut line = wide(logon.command_line.encode_utf16())?;
    let folder = wide(logon.folder.as_os_str().encode_wide())?;
    let environment = environment_block(logon.environment)?;
    // This call always may give the process a new console; the show flag with its zero value (hide) covers that.
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        ..Default::default()
    };
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: the call takes no pointer; it only reads flags of this process.
    let before = unsafe { GetErrorMode() };
    // SAFETY: the call takes no pointer; it only sets flags of this process.
    unsafe { SetErrorMode(before | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX) };
    // SAFETY: `user`, `local_domain`, the password, `line` (writable) and `folder` are NUL-terminated; `environment`
    // is a UTF-16 block with its two zeros, as its flag announces; `startup` has its size and no pointer set; all of
    // them live during the call, and `made` is a valid place for the result.
    let created = unsafe {
        CreateProcessWithLogonW(
            user.as_ptr(),
            local_domain.as_ptr(),
            logon.password.wide().as_ptr(),
            0, // no profile is loaded
            null(),
            line.as_mut_ptr(),
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            folder.as_ptr(),
            &startup,
            &mut made,
        )
    };
    // Read at once: a later call may replace the error of this one.
    let error = io::Error::last_os_error();
    // SAFETY: the call takes no pointer; it puts the earlier flags back.
    unsafe { SetErrorMode(before) };
    if created == 0 {
        return Err(error);
    }
    // SAFETY: the call succeeded, so the thread handle is open and nothing else owns it; it is closed here.
    drop(unsafe { OwnedHandle::from_raw_handle(made.hThread) });
    // SAFETY: the call succeeded, so the process handle is open and nothing else owns it; drop closes it.
    Ok(Runner(unsafe { OwnedHandle::from_raw_handle(made.hProcess) }))
}

impl Runner {
    /// The exit code, if the process has ended; it does not wait.
    pub fn poll(&self) -> io::Result<Option<u32>> {
        self.ended_within(0)
    }

    /// Ends the process, not the processes it started. One that has ended already is no error.
    pub fn terminate(&self) -> io::Result<()> {
        // SAFETY: `self` owns an open process handle.
        if unsafe { TerminateProcess(self.0.as_raw_handle(), TERMINATED) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        self.poll()?.map(|_| ()).ok_or(error)
    }

    /// Waits at most `limit` for the process to end; after that it is terminated and the answer is `TimedOut`.
    pub fn wait(&self, limit: Duration) -> io::Result<Outcome> {
        let millis = u32::try_from(limit.as_millis()).unwrap_or(INFINITE).min(INFINITE - 1);
        if let Some(code) = self.ended_within(millis)? {
            return Ok(Outcome::Exited(code));
        }
        self.terminate()?;
        // Termination is asynchronous.
        match self.ended_within(DRAIN_MILLIS)? {
            Some(_) => Ok(Outcome::TimedOut),
            None => Err(io::Error::other("the terminated process is still active")),
        }
    }

    fn ended_within(&self, millis: u32) -> io::Result<Option<u32>> {
        // SAFETY: `self` owns an open process handle.
        match unsafe { WaitForSingleObject(self.0.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: the process handle is open, and `code` is a valid place for the result.
                if unsafe { GetExitCodeProcess(self.0.as_raw_handle(), &mut code) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(Some(code))
            }
            WAIT_TIMEOUT => Ok(None),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::ERROR_LOGON_FAILURE;

    #[test]
    fn an_unknown_user_is_an_error_without_the_password() {
        let secret = "made-up-Pa55word";
        let logon = Logon {
            user: "kapel-no-such-user",
            password: &Password::of_test(secret),
            command_line: "cmd.exe /d /c exit 0",
            environment: &[("SystemRoot", r"C:\Windows")],
            folder: &std::env::temp_dir(),
        };
        let error = start(&logon).err().unwrap();
        assert_eq!(error.raw_os_error(), Some(ERROR_LOGON_FAILURE as i32));
        assert!(!format!("{error} {error:?}").contains(secret));
    }
}
