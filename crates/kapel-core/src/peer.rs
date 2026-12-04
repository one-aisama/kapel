//! Peer check: whether a client of the core's socket is an agent process of this core (R-021, R-100).
//!
//! Only Linux can tell: there the peer process id comes from the socket credentials and the rest from `/proc`.
//! On other systems [`is_agent_client`] always answers false: every client is taken as the owner.

use crate::channel::UnixStream;

/// The environment variable that holds the process id of the core in the processes of its sessions.
pub const MARKER: &str = "KAPEL_CORE";

/// Whether this system can tell an agent client of the socket from the owner: only Linux can.
pub const CHECKS_CLIENTS: bool = cfg!(target_os = "linux");

/// More parents than any real chain has; a longer walk means the answers of the lookup form a loop.
const MAX_DEPTH: usize = 4096;

/// Whether process `pid` is an agent of the core with process id `own`: a proper descendant of it, or a holder of
/// its marker. `parent` gives a parent id (0 for none), `environ` the NUL separated environment; `None` means
/// unreadable, and what cannot be read counts as an agent.
pub fn is_agent(
    pid: u32,
    own: u32,
    parent: impl Fn(u32) -> Option<u32>,
    environ: impl Fn(u32) -> Option<Vec<u8>>,
) -> bool {
    if pid == own {
        return false;
    }
    // Only the client's environment is read: that of a system ancestor is closed to an ordinary user.
    let marker = format!("{MARKER}={own}");
    match environ(pid) {
        Some(all) if !all.split(|&byte| byte == 0).any(|entry| entry == marker.as_bytes()) => {}
        _ => return true,
    }
    let mut current = pid;
    for _ in 0..MAX_DEPTH {
        match parent(current) {
            Some(0) => return false,
            Some(next) if next != own => current = next,
            _ => return true,
        }
    }
    true
}

/// [`is_agent`] over the live processes of this system.
#[cfg(target_os = "linux")]
pub fn is_agent_process(pid: u32, own: u32) -> bool {
    let parent = |id: u32| {
        let stat = std::fs::read(format!("/proc/{id}/stat")).ok()?;
        parent_in_stat(&String::from_utf8_lossy(&stat))
    };
    is_agent(pid, own, parent, |id| std::fs::read(format!("/proc/{id}/environ")).ok())
}

/// The parent id in the text of `/proc/<pid>/stat`. The process name may hold spaces and brackets, so the fields
/// are counted from its last closing bracket: the state, then the parent.
#[cfg(target_os = "linux")]
fn parent_in_stat(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// Whether the client at the other end of the accepted `stream` is an agent process of this core.
#[cfg(target_os = "linux")]
pub fn is_agent_client(stream: &UnixStream) -> bool {
    let Ok(peer) = rustix::net::sockopt::socket_peercred(stream) else {
        return true;
    };
    let pid = peer.pid.as_raw_nonzero().get();
    u32::try_from(pid).map_or(true, |pid| is_agent_process(pid, std::process::id()))
}

/// Whether the client at the other end of the accepted `stream` is an agent process: never known on this system.
#[cfg(not(target_os = "linux"))]
pub fn is_agent_client(_stream: &UnixStream) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: u32 = 100;

    /// Asks about `pid` in a made-up system: 100 is the core, 200 its child, 300 its grandchild, 400 unrelated,
    /// 500 detached with the marker, 600 detached with another core's marker, 700 has no readable parent,
    /// 800 no readable environment.
    fn ask(pid: u32) -> bool {
        let parent = |id| match id {
            200 => Some(OWN),
            300 => Some(200),
            OWN | 400 | 500 | 600 | 800 => Some(1),
            1 => Some(0),
            _ => None,
        };
        let environ = |id| match id {
            500 => Some(b"A=1\0KAPEL_CORE=100\0".to_vec()),
            600 => Some(b"KAPEL_CORE=1000\0".to_vec()),
            800 => None,
            _ => Some(b"A=1\0".to_vec()),
        };
        is_agent(pid, OWN, parent, environ)
    }

    #[test]
    fn only_linux_checks_clients() {
        assert_eq!(CHECKS_CLIENTS, cfg!(target_os = "linux"));
    }

    #[test]
    fn descendants_marked_and_unreadable_processes_are_agents() {
        for pid in [200, 300, 500, 700, 800] {
            assert!(ask(pid), "{pid}");
        }
        for pid in [OWN, 400, 600] {
            assert!(!ask(pid), "{pid}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_real_child_is_an_agent_and_this_process_is_not() -> std::io::Result<()> {
        let own = std::process::id();
        let mut child = std::process::Command::new("sleep").arg("30").spawn()?;
        let seen = is_agent_process(child.id(), own);
        child.kill()?;
        child.wait()?;
        assert!(seen);
        let (accepted, _client) = UnixStream::pair()?;
        assert!(!is_agent_client(&accepted));
        Ok(())
    }
}
