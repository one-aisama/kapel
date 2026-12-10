//! Peer check: whether a client of the core's socket is an agent process of this core (R-021, R-100).
//!
//! Linux, Windows and macOS can tell. On Linux the peer process id comes from the socket credentials and the rest
//! from `/proc`: a client is an agent when it descends from the core or holds its marker. On Windows and macOS the
//! peer id and the parents come from the system, but the environment of another process is not read there, so the
//! marker of detached sessions cannot be seen: a client is an agent only when it is a proper descendant of the core.
//! On other systems [`is_agent_client`] always answers false: every client is taken as the owner.

use crate::channel::UnixStream;

/// The environment variable that holds the process id of the core in the processes of its sessions.
pub const MARKER: &str = "KAPEL_CORE";

/// Whether this system can tell an agent client of the socket from the owner: Linux, Windows and macOS can.
pub const CHECKS_CLIENTS: bool = cfg!(any(target_os = "linux", windows, target_os = "macos"));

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
    // Windows reuses process ids, so rings of parents occur; an id that comes twice is a ring that never meets
    // the core, and the client does not descend from it.
    let mut visited = std::collections::HashSet::from([pid]);
    for _ in 0..MAX_DEPTH {
        match parent(current) {
            Some(0) => return false,
            Some(next) if next != own => {
                if !visited.insert(next) {
                    return false;
                }
                current = next;
            }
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

/// Whether the client at the other end of the accepted `stream` is an agent process: a proper descendant of this
/// process, as the environment of another process is not read here; one whose id is unknown counts as an agent.
#[cfg(any(windows, target_os = "macos"))]
pub fn is_agent_client(stream: &UnixStream) -> bool {
    #[cfg(target_os = "macos")]
    use crate::peer_macos::{parent_of, peer_pid};
    #[cfg(windows)]
    use crate::peer_windows::{parent_of, peer_pid};
    peer_pid(stream).is_none_or(|pid| is_agent(pid, std::process::id(), parent_of, |_| Some(Vec::new())))
}

/// Whether the client at the other end of the accepted `stream` is an agent process: never known on this system.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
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
    fn a_ring_of_parents_that_misses_the_core_is_no_agent_and_ends_at_once() {
        let calls = std::cell::Cell::new(0);
        let parent = |id| {
            calls.set(calls.get() + 1);
            match id {
                5 => Some(692),
                692 => Some(1008),
                1008 => Some(692),
                _ => None,
            }
        };
        assert!(!is_agent(5, OWN, parent, |_| Some(Vec::new())));
        assert!(calls.get() <= 4, "the walk made {} lookups", calls.get());
    }

    #[test]
    fn linux_windows_and_macos_check_clients() {
        assert_eq!(
            CHECKS_CLIENTS,
            cfg!(any(target_os = "linux", windows, target_os = "macos"))
        );
    }

    /// The socket of the serving test process, given to the child that is its own test executable.
    const SOCKET: &str = "KAPEL_PEER_TEST_SOCKET";
    const PAUSE: &str = "{\"type\":\"command\",\"command\":\"pause\",\"args\":{}}";

    #[test]
    fn a_child_process_is_refused_through_the_server_and_this_process_is_not() -> Result<(), Box<dyn std::error::Error>>
    {
        use std::{sync::Arc, sync::atomic::AtomicBool, time::Duration};
        let wait = Duration::from_secs(60);
        if let Some(socket) = std::env::var_os(SOCKET) {
            println!(
                "REPLY {}",
                crate::server::request(socket.as_ref(), PAUSE, wait)?.join(" ")
            );
            return Ok(());
        }
        if !CHECKS_CLIENTS {
            return Ok(());
        }
        let dir = crate::core::TmpDir::new("peer", "child")?;
        let core = crate::core::Core::open_quiet(&dir.join("j.jsonl"))?;
        let (socket, stop) = (dir.join("s.sock"), Arc::new(AtomicBool::new(false)));
        let (s, t) = (socket.clone(), stop.clone());
        let server = std::thread::spawn(move || crate::server::serve(core, &s, t));
        while !crate::channel::is_socket(&socket).unwrap_or(false) && !server.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
        }
        let own = crate::server::request(&socket, PAUSE, wait)?.join(" ");
        let name = "peer::tests::a_child_process_is_refused_through_the_server_and_this_process_is_not";
        let child = std::process::Command::new(std::env::current_exe()?)
            .args([name, "--exact", "--nocapture"])
            .env(SOCKET, &socket)
            .output()?;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        server.join().map_err(|_| "server panicked")??;
        let child = String::from_utf8_lossy(&child.stdout);
        assert!(own.contains("\"ack\"") && !own.contains("refused"), "{own}");
        let reply = child.lines().find(|l| l.starts_with("REPLY ")).unwrap_or("");
        assert!(
            reply.contains("owner actions come only from the owner") && !reply.contains("\"ack\""),
            "{child}"
        );
        Ok(())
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

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_parent_of_the_test_process_is_not_an_agent_of_it() {
        #[cfg(target_os = "macos")]
        use crate::peer_macos::parent_of;
        #[cfg(windows)]
        use crate::peer_windows::parent_of;
        let own = std::process::id();
        let parent = parent_of(own);
        let mut chain = Vec::new();
        let mut next = parent;
        while let Some(pid) = next.filter(|&pid| pid != 0 && chain.len() < 64) {
            let verdict = is_agent(pid, own, parent_of, |_| Some(Vec::new()));
            chain.push((pid, verdict));
            next = parent_of(pid);
        }
        assert!(
            parent.is_some_and(|parent| !is_agent(parent, own, parent_of, |_| Some(Vec::new()))),
            "test process {own}, parent {parent:?}, ancestors with is_agent: {chain:?}"
        );
    }
}
