//! macOS peer lookup: the process of a socket client and the parent of a process (R-021).
//!
//! UNCHECKED on a real macOS device: the build machines have none, so this code has never been compiled or run there.

use std::mem::size_of;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

/// The process id of the client at the other end of a socket; `None` when the system cannot tell.
pub fn peer_pid(stream: &UnixStream) -> Option<u32> {
    let mut pid: libc::pid_t = 0;
    let mut len = size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: the descriptor is open as long as `stream` is borrowed; the output is a live pid_t whose size is
    // passed in `len`, which is a live socklen_t.
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            0, // SOL_LOCAL
            2, // LOCAL_PEERPID
            (&raw mut pid).cast(),
            &mut len,
        )
    };
    if status != 0 || pid <= 0 {
        return None;
    }
    u32::try_from(pid).ok()
}

/// The parent process id of `pid`, read with the short flavor that has no same-user check; `None` when the process is gone or the system refuses.
pub fn parent_of(pid: u32) -> Option<u32> {
    let pid = libc::c_int::try_from(pid).ok()?;
    // SAFETY: proc_bsdshortinfo is plain data for which all-zero bytes are valid.
    let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
    // SAFETY: the buffer is a live proc_bsdshortinfo and `size` is its exact size in bytes; no other argument is a pointer.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast(), size) };
    if got < size {
        return None;
    }
    Some(info.pbsi_ppid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_pid_of_a_socket_pair_is_this_process() {
        let (a, _b) = UnixStream::pair().expect("pair");
        assert_eq!(peer_pid(&a), Some(std::process::id()));
    }

    #[test]
    fn parent_of_a_spawned_child_is_this_process() {
        let mut child = std::process::Command::new("sleep").arg("5").spawn().expect("spawn");
        let parent = parent_of(child.id());
        child.kill().expect("kill");
        child.wait().expect("wait");
        assert_eq!(parent, Some(std::process::id()));
    }

    #[test]
    fn parent_of_init_is_the_kernel_even_without_root() {
        assert_eq!(parent_of(1), Some(0));
    }

    #[test]
    fn parent_of_an_impossible_pid_is_none() {
        assert_eq!(parent_of(u32::MAX), None);
    }
}
