//! Windows peer lookup: the process of a socket client and the parent of a process (R-021, R-133).

use std::os::windows::io::AsRawSocket;

use uds_windows::UnixStream;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Networking::WinSock::{SIO_AF_UNIX_GETPEERPID, WSAIoctl};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32, Process32First, Process32Next, TH32CS_SNAPPROCESS,
};

/// The process id of the client at the other end of an accepted socket; `None` when the system cannot tell.
pub fn peer_pid(stream: &UnixStream) -> Option<u32> {
    let mut pid: u32 = 0;
    let mut returned: u32 = 0;
    // SAFETY: the socket is open as long as `stream` is borrowed; the output buffer is a live u32 whose size is
    // passed, `returned` is a live u32, and there is no input buffer, overlapped structure or completion routine.
    let status = unsafe {
        WSAIoctl(
            stream.as_raw_socket() as usize,
            SIO_AF_UNIX_GETPEERPID,
            std::ptr::null(),
            0,
            (&raw mut pid).cast(),
            size_of::<u32>() as u32,
            &mut returned,
            std::ptr::null_mut(),
            None,
        )
    };
    (status == 0 && returned == size_of::<u32>() as u32).then_some(pid)
}

/// The parent process id of `pid`; 0 when it has no parent entry that is alive; `None` when the process list
/// cannot be read.
pub fn parent_of(pid: u32) -> Option<u32> {
    // SAFETY: the call takes plain values and returns a handle or INVALID_HANDLE_VALUE, which is checked.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: PROCESSENTRY32 is plain data, for which all zeros is a valid value.
    let mut entry: PROCESSENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32>() as u32;
    let mut all = Vec::new();
    // SAFETY: `snapshot` is a valid handle until closed below and `entry` is a live structure with `dwSize` set.
    let mut more = unsafe { Process32First(snapshot, &mut entry) } != 0;
    while more {
        all.push((entry.th32ProcessID, entry.th32ParentProcessID));
        // SAFETY: as for Process32First.
        more = unsafe { Process32Next(snapshot, &mut entry) } != 0;
    }
    // SAFETY: `snapshot` is a valid handle that is closed exactly once, here.
    unsafe { CloseHandle(snapshot) };
    let parent = all.iter().find(|(id, _)| *id == pid)?.1;
    Some(if all.iter().any(|(id, _)| *id == parent) {
        parent
    } else {
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uds_windows::UnixListener;

    #[test]
    fn peer_of_a_client_in_this_process_is_this_process() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("kapel-peer-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        let _client = UnixStream::connect(&path)?;
        let (accepted, _) = listener.accept()?;
        assert_eq!(peer_pid(&accepted), Some(std::process::id()));
        drop(listener);
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[test]
    fn parent_of_a_spawned_child_is_this_process() -> std::io::Result<()> {
        let mut child = std::process::Command::new("ping")
            .args(["-n", "20", "127.0.0.1"])
            .spawn()?;
        let parent = parent_of(child.id());
        child.kill()?;
        child.wait()?;
        assert_eq!(parent, Some(std::process::id()));
        Ok(())
    }

    #[test]
    fn parent_of_an_unknown_process_is_not_this_process() {
        assert_ne!(parent_of(u32::MAX), Some(std::process::id()));
    }
}
