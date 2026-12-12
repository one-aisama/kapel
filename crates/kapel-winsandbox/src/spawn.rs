//! The start of a process under a restricted token in a job, and the wait for its end (R-077, R-133).

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsHandle, AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, EXTENDED_STARTUPINFO_PRESENT,
    GetExitCodeProcess, INFINITE, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW, WaitForSingleObject,
};

use crate::attrs::{AttributeList, StdHandles};
use crate::cmdline::environment_block;
use crate::job::Job;
use crate::token::Token;

/// The exit code given to the processes that this module terminates.
const TERMINATED: u32 = 1;
/// How long the processes of a terminated job may take to be gone.
const DRAIN: Duration = Duration::from_secs(10);

/// What a new process is started with.
pub struct Start<'a> {
    /// The whole command line, quoted as `cmdline::command_line` does it.
    pub command_line: &'a str,
    /// The whole environment, pairs of name and value; nothing else is inherited.
    pub environment: &'a [(&'a str, &'a str)],
    /// The working folder.
    pub folder: &'a Path,
    /// The desktop, `station\desktop`; `None` is the desktop of this process.
    pub desktop: Option<&'a str>,
}

/// How the wait for a process ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The process ended with this exit code.
    Exited(u32),
    /// The time limit passed first.
    TimedOut,
}

/// A started process and the job it runs in.
pub struct Process<'a> {
    process: OwnedHandle,
    job: &'a Job,
}

/// Starts a process under `token` in `job`, with no console window. It inherits the handles of `std` and no other.
/// Error dialogs are switched off for this process first, and the new one inherits that.
pub fn spawn<'a>(token: &Token, job: &'a Job, std: &StdHandles, start: &Start) -> io::Result<Process<'a>> {
    let mut line = wide(start.command_line.encode_utf16())?;
    let folder = wide(start.folder.as_os_str().encode_wide())?;
    let mut desktop = start.desktop.map(|name| wide(name.encode_utf16())).transpose()?;
    let environment = environment_block(start.environment)?;
    let mut attributes = AttributeList::new(std, job)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = std.input().as_raw_handle();
    startup.StartupInfo.hStdOutput = std.output().as_raw_handle();
    startup.StartupInfo.hStdError = std.output().as_raw_handle();
    startup.StartupInfo.lpDesktop = desktop.as_mut().map_or(null_mut(), |name| name.as_mut_ptr());
    startup.lpAttributeList = attributes.as_ptr();
    let flags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
    let mut made = PROCESS_INFORMATION::default();
    // SAFETY: the call takes no pointer; it only sets flags of this process.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX) };
    // SAFETY: the token is open; `line` (writable), `folder` and `desktop` are NUL-terminated; `environment` is a
    // UTF-16 block with its two zeros; `startup` is the extended structure its size and flag announce, with a live
    // attribute list and open handles; all of them live during the call, and `made` is a valid place for the result.
    let created = unsafe {
        CreateProcessAsUserW(
            token.as_handle().as_raw_handle(),
            null(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            flags,
            environment.as_ptr().cast(),
            folder.as_ptr(),
            &startup.StartupInfo,
            &mut made,
        )
    };
    if created == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so the thread handle is open and nothing else owns it; it is closed here.
    drop(unsafe { OwnedHandle::from_raw_handle(made.hThread) });
    // SAFETY: the call succeeded, so the process handle is open and nothing else owns it; drop closes it.
    let process = unsafe { OwnedHandle::from_raw_handle(made.hProcess) };
    Ok(Process { process, job })
}

impl Process<'_> {
    /// Waits at most `limit` for the process to end. In every case the job is then terminated, so that no process
    /// of it is left, and the call returns when it has no active process.
    pub fn wait(self, limit: Duration) -> io::Result<Outcome> {
        let millis = u32::try_from(limit.as_millis()).unwrap_or(INFINITE).min(INFINITE - 1);
        // SAFETY: `self` owns an open process handle.
        let outcome = match unsafe { WaitForSingleObject(self.process.as_raw_handle(), millis) } {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: the process handle is open, and `code` is a valid place for the result.
                if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Outcome::Exited(code)
            }
            WAIT_TIMEOUT => Outcome::TimedOut,
            _ => return Err(io::Error::last_os_error()),
        };
        self.job.terminate(TERMINATED)?;
        // Termination is asynchronous.
        let begun = Instant::now();
        while self.job.active_processes()? > 0 {
            if begun.elapsed() > DRAIN {
                return Err(io::Error::other("processes of the terminated job are still active"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(outcome)
    }
}

/// `units` with the closing zero; a zero inside is an error.
pub(crate) fn wide(units: impl Iterator<Item = u16>) -> io::Result<Vec<u16>> {
    let mut text: Vec<u16> = units.collect();
    if text.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "a text holds a zero"));
    }
    text.push(0);
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sid::Sid;
    use kapel_model::testdir::TestDir;

    /// Runs `cmd.exe /d /c command` and gives the outcome and the active processes left in its job.
    fn run(name: &str, command: &str, limit: Duration) -> (Outcome, u32) {
        let made_up = Sid::from_text("S-1-5-21-1111-2222-3333-4444").unwrap();
        let logon = Sid::current_logon().unwrap();
        let everyone = Sid::from_text("S-1-1-0").unwrap();
        let token = Token::write_restricted(&[&made_up, &logon, &everyone], &[&logon, &made_up]).unwrap();
        let job = Job::kill_on_close().unwrap();
        let folder = TestDir::new(&format!("spawn-{name}")).unwrap();
        let path = folder.join("out");
        let std = StdHandles::new(&path).unwrap();
        let root = std::env::var("SystemRoot").unwrap();
        let start = Start {
            command_line: &format!(r"{root}\System32\cmd.exe /d /c {command}"),
            environment: &[("SystemRoot", &root)],
            folder: &folder,
            desktop: None,
        };
        let outcome = spawn(&token, &job, &std, &start).unwrap().wait(limit).unwrap();
        let active = job.active_processes().unwrap();
        drop(std);
        std::fs::remove_file(&path).unwrap();
        (outcome, active)
    }

    #[test]
    fn the_exit_code_comes_back() {
        assert_eq!(run("exit", "exit 7", Duration::from_secs(60)), (Outcome::Exited(7), 0));
    }

    #[test]
    fn a_long_command_is_timed_out_and_its_job_is_emptied() {
        let command = r"%SystemRoot%\System32\ping.exe -n 60 127.0.0.1";
        assert_eq!(run("long", command, Duration::from_secs(2)), (Outcome::TimedOut, 0));
    }
}
