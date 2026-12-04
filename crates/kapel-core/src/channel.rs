//! Local channel layer: one socket API on Linux and Windows, the one place of the core that knows the OS.

use std::io;
use std::path::Path;

#[cfg(unix)]
pub use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
pub use uds_windows::{UnixListener, UnixStream};

/// Whether `path` itself is a socket file; links are never followed. A missing path is `NotFound`.
pub fn is_socket(path: &Path) -> io::Result<bool> {
    let meta = std::fs::symlink_metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        Ok(meta.file_type().is_socket())
    }
    // std has no socket type on Windows: a socket file is an empty reparse point with a tag of its own. Other kinds
    // (app execution aliases) look the same in the metadata, so the tag decides.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const DIRECTORY: u32 = 0x10;
        const REPARSE_POINT: u32 = 0x400;
        let kind = meta.file_attributes() & (DIRECTORY | REPARSE_POINT);
        let shaped = kind == REPARSE_POINT && !meta.file_type().is_symlink() && meta.len() == 0;
        Ok(shaped && has_socket_tag(path)?)
    }
}

/// Whether the reparse tag of `path` is that of a socket. std does not give the tag, so the system's `fsutil` reads it;
/// a failed query is an error, never a guess.
#[cfg(windows)]
fn has_socket_tag(path: &Path) -> io::Result<bool> {
    let args = ["reparsepoint".as_ref(), "query".as_ref(), path.as_os_str()];
    let text = crate::channel_acl::system_tool("fsutil.exe", args)?;
    // The first line gives the tag; its words follow the system language, the hex number does not.
    Ok(text.lines().next().is_some_and(|line| line.contains("0x80000023")))
}

/// Lets only the owner reach the socket file at `path`: mode 0600.
#[cfg(unix)]
pub fn owner_only(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

/// Lets only the owner prove access to the socket at `socket`: a fresh key in a file that only they can read.
#[cfg(windows)]
pub fn owner_only(socket: &Path) -> io::Result<()> {
    key::owner_only(socket)
}

/// The access key file next to the socket file. Windows does not enforce a socket file's access list on connect.
#[cfg(windows)]
mod key {
    use super::{UnixStream, remove_if_present};
    use crate::channel_acl::restrict_to_user;
    use std::fs::OpenOptions;
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    const SHARING_VIOLATION: i32 = 32;
    const TRIES: u32 = 50;
    const PAUSE: Duration = Duration::from_millis(20);
    /// Two hex characters for each of the 32 random bytes.
    const LENGTH: usize = 64;
    /// The longest a client may take to send its whole key; long enough for a client on a loaded machine.
    const ADMIT_WAIT: Duration = Duration::from_secs(10);
    /// The longest a client waits for the key file: a loaded core may be slow to run the tools that restrict it.
    const KEY_WAIT: Duration = Duration::from_secs(10);

    /// The socket path with `.key` appended.
    pub fn path(socket: &Path) -> PathBuf {
        let mut name = socket.as_os_str().to_owned();
        name.push(".key");
        name.into()
    }

    /// Runs `step` again, a bounded number of times, while another handle to the file blocks it.
    fn retry<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
        for _ in 1..TRIES {
            match step() {
                Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => std::thread::sleep(PAUSE),
                done => return done,
            }
        }
        step()
    }

    /// Replaces the key file with one that holds a fresh key; on failure no key file is left.
    pub fn owner_only(socket: &Path) -> io::Result<()> {
        let file = path(socket);
        remove_if_present(&file)?;
        let written = write_new(&file);
        if written.is_err() {
            // The first error is the one to report.
            let _ = retry(|| remove_if_present(&file));
        }
        written
    }

    /// Writes 32 random bytes as 64 hex characters to a new file, restricted while it is still empty.
    fn write_new(file: &Path) -> io::Result<()> {
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(io::Error::other)?;
        drop(OpenOptions::new().write(true).create_new(true).open(file)?);
        restrict_to_user(file)?;
        // No sharing: the open fails while anyone who opened the empty file can still read it, and bars new readers.
        let mut handle = retry(|| OpenOptions::new().write(true).share_mode(0).open(file))?;
        let hex: Vec<String> = secret.iter().map(|byte| format!("{byte:02x}")).collect();
        handle.write_all(hex.concat().as_bytes())
    }

    /// The key from the file next to `socket`, waiting up to `KEY_WAIT` while it is missing, incomplete or being written.
    pub fn read(socket: &Path) -> io::Result<Vec<u8>> {
        let file = path(socket);
        let deadline = Instant::now() + KEY_WAIT;
        loop {
            let found = std::fs::read(&file);
            let unfinished = match &found {
                Err(e) => e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(SHARING_VIOLATION),
                Ok(key) => key.len() < LENGTH,
            };
            if !unfinished || Instant::now() >= deadline {
                return found.and_then(whole);
            }
            std::thread::sleep(PAUSE);
        }
    }

    fn whole(key: Vec<u8>) -> io::Result<Vec<u8>> {
        if key.len() == LENGTH {
            Ok(key)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the access key file is not a key",
            ))
        }
    }

    fn denied() -> io::Error {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the client did not send the access key",
        )
    }

    /// Reads exactly the key's length from the client, all of it within one deadline, and compares it with the key.
    pub fn admit(stream: &mut UnixStream, socket: &Path) -> io::Result<()> {
        let key = whole(std::fs::read(path(socket))?)?;
        // Polled without a receive timeout: on Windows a timed-out receive leaves the socket state indeterminate.
        stream.set_nonblocking(true)?;
        let deadline = Instant::now() + ADMIT_WAIT;
        let mut sent = [0u8; LENGTH];
        let mut filled = 0;
        while filled < LENGTH {
            if Instant::now() >= deadline {
                return Err(denied());
            }
            match stream.read(&mut sent[filled..]) {
                Ok(count) if count > 0 => filled += count,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(PAUSE),
                _ => return Err(denied()),
            }
        }
        // Every byte is looked at, so the time taken does not tell how much of a wrong key was right.
        let difference = sent.iter().zip(&key).fold(0, |all, (a, b)| all | (a ^ b));
        if std::hint::black_box(difference) != 0 {
            return Err(denied());
        }
        // An accepted socket takes over the non-blocking mode of its listener; the caller gets a blocking one.
        stream.set_nonblocking(false)
    }
}

/// Opens a client connection to the socket at `socket`.
#[cfg(unix)]
pub fn connect(socket: &Path) -> io::Result<UnixStream> {
    UnixStream::connect(socket)
}

/// Opens a client connection to the socket at `socket` and proves access: the key goes before anything else.
#[cfg(windows)]
pub fn connect(socket: &Path) -> io::Result<UnixStream> {
    use std::io::Write;
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(&key::read(socket)?)?;
    Ok(stream)
}

/// Checks an accepted client before anything else is read from it; the socket file's mode 0600 already did.
#[cfg(unix)]
pub fn admit(_stream: &mut UnixStream, _socket: &Path) -> io::Result<()> {
    Ok(())
}

/// Checks an accepted client before anything else is read from it: it must send the key, or it is `PermissionDenied`.
#[cfg(windows)]
pub fn admit(stream: &mut UnixStream, socket: &Path) -> io::Result<()> {
    key::admit(stream, socket)
}

/// Removes the socket file and, on Windows, its key file; a missing one is not an error.
pub fn remove(socket: &Path) -> io::Result<()> {
    #[cfg(windows)]
    remove_if_present(&key::path(socket))?;
    remove_if_present(socket)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TmpDir;
    use std::io::{BufRead, BufReader, Write};
    use std::time::Duration;

    type R = io::Result<()>;
    const WAIT: Option<Duration> = Some(Duration::from_secs(3));

    fn read_line(stream: &UnixStream) -> io::Result<String> {
        let mut line = String::new();
        BufReader::new(stream.try_clone()?).read_line(&mut line)?;
        Ok(line)
    }

    #[test]
    fn bind_then_connect_carries_a_line_both_ways() -> R {
        let dir = TmpDir::new("channel", "lines")?;
        let listener = UnixListener::bind(dir.join("s.sock"))?;
        let mut client = UnixStream::connect(dir.join("s.sock"))?;
        let (mut server, _) = listener.accept()?;
        for stream in [&client, &server] {
            stream.set_read_timeout(WAIT)?;
            stream.set_write_timeout(WAIT)?;
        }
        writeln!(client, "ping")?;
        assert_eq!(read_line(&server)?, "ping\n");
        writeln!(server, "pong")?;
        assert_eq!(read_line(&client)?, "pong\n");
        Ok(())
    }

    #[test]
    fn only_a_socket_file_is_a_socket() -> R {
        let dir = TmpDir::new("channel", "kinds")?;
        let (socket, file) = (dir.join("s.sock"), dir.join("f"));
        let _listener = UnixListener::bind(&socket)?;
        std::fs::write(&file, "data")?;
        assert!(is_socket(&socket)?);
        assert!(!is_socket(&file)?);
        assert!(!is_socket(&dir)?);
        let missing = is_socket(&dir.join("none")).map_err(|e| e.kind());
        assert_eq!(missing, Err(io::ErrorKind::NotFound));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_socket_is_not_a_socket() -> R {
        let dir = TmpDir::new("channel", "link")?;
        let (socket, link) = (dir.join("s.sock"), dir.join("l"));
        let _listener = UnixListener::bind(&socket)?;
        std::os::unix::fs::symlink(&socket, &link)?;
        assert!(!is_socket(&link)?);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_directory_junction_is_not_a_socket() -> R {
        let dir = TmpDir::new("channel", "junction")?;
        let (target, junction) = (dir.join("target"), dir.join("junction"));
        std::fs::create_dir(&target)?;
        let mut mklink = std::process::Command::new("cmd.exe");
        let made = mklink
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output()?;
        assert!(made.status.success());
        assert!(!is_socket(&junction)?);
        Ok(())
    }

    /// App execution aliases are empty reparse points that are not links, as sockets are. Only Windows creates them, so
    /// this looks at those the current user has; a system without any leaves nothing to check.
    #[cfg(windows)]
    #[test]
    fn an_app_execution_alias_is_not_a_socket() -> R {
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("no LOCALAPPDATA"))?;
        let apps = Path::new(&local).join("Microsoft").join("WindowsApps");
        let entries = match std::fs::read_dir(apps) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            entries => entries?,
        };
        for entry in entries {
            let path = entry?.path();
            assert!(!is_socket(&path)?, "{}", path.display());
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn owner_only_gives_mode_0600() -> R {
        use std::os::unix::fs::PermissionsExt;
        let dir = TmpDir::new("channel", "mode")?;
        let socket = dir.join("s.sock");
        let _listener = UnixListener::bind(&socket)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o666))?;
        owner_only(&socket)?;
        assert_eq!(std::fs::metadata(&socket)?.permissions().mode() & 0o777, 0o600);
        Ok(())
    }

    #[test]
    fn connect_is_admitted_and_the_next_line_arrives_whole() -> R {
        let dir = TmpDir::new("channel", "admit")?;
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket)?;
        owner_only(&socket)?;
        let mut client = connect(&socket)?;
        client.set_write_timeout(WAIT)?;
        // The line is already waiting behind the key when admit reads: an admit that reads past the key takes it.
        writeln!(client, "ping")?;
        let (mut server, _) = listener.accept()?;
        admit(&mut server, &socket)?;
        server.set_read_timeout(WAIT)?;
        assert_eq!(read_line(&server)?, "ping\n");
        Ok(())
    }

    /// A core listens before its key file is written, and writing it may take long on a loaded machine.
    #[cfg(windows)]
    #[test]
    fn a_client_waits_for_a_key_that_is_written_late() -> R {
        let dir = TmpDir::new("channel", "late")?;
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket)?;
        let _client = std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                std::thread::sleep(Duration::from_secs(2));
                owner_only(&socket)
            });
            let client = connect(&socket);
            let written = writer.join().map_err(|_| io::Error::other("the key writer panicked"))?;
            written.and(client)
        })?;
        let (mut server, _) = listener.accept()?;
        admit(&mut server, &socket)
    }

    /// The security descriptor of the file as SDDL, read as channel_acl's tests do: `icacls /save` names accounts by
    /// SID in a UTF-16 file, so the console code page does not matter.
    #[cfg(windows)]
    fn sddl(path: &Path) -> io::Result<String> {
        let saved = path.with_extension("saved");
        let mut icacls = std::process::Command::new("icacls.exe");
        let run = icacls.arg(path).arg("/save").arg(&saved).output()?;
        assert!(run.status.success());
        let bytes = std::fs::read(&saved)?;
        let pairs = bytes.as_chunks::<2>().0.iter();
        let units: Vec<u16> = pairs.map(|pair| u16::from_le_bytes(*pair)).collect();
        let text = String::from_utf16(&units).map_err(io::Error::other)?;
        let line = text.lines().nth(1).ok_or_else(|| io::Error::other("no SDDL saved"))?;
        Ok(line.to_owned())
    }

    #[cfg(windows)]
    #[test]
    fn the_key_file_holds_a_key_only_the_current_user_can_read() -> R {
        let dir = TmpDir::new("channel", "key")?;
        let socket = dir.join("s.sock");
        owner_only(&socket)?;
        let file = dir.join("s.sock.key");
        let key = std::fs::read_to_string(&file)?;
        assert_eq!(key.len(), 64);
        assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
        // channel_acl's tests show what restrict_to_user leaves: the current user's entry and, inside the sandbox,
        // that of the step's run.
        let reference = dir.join("reference");
        std::fs::write(&reference, "")?;
        crate::channel_acl::restrict_to_user(&reference)?;
        let found = sddl(&file)?;
        let value = std::env::var(crate::channel_acl::STEP_SID_VAR).ok();
        let step = crate::channel_acl::step_sid(value.as_deref());
        assert_eq!(found.matches('(').count(), 1 + usize::from(step.is_some()), "{found}");
        if let Some(sid) = step {
            assert!(found.contains(&format!("(A;;FA;;;{sid})")), "{found}");
        }
        let parts = |line: &str| {
            let mut parts: Vec<String> = line.split(['(', ')']).map(str::to_owned).collect();
            parts.sort();
            parts
        };
        assert_eq!(parts(&found), parts(&sddl(&reference)?));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn each_call_gives_a_new_key_and_remove_takes_the_key_file() -> R {
        let dir = TmpDir::new("channel", "rekey")?;
        let socket = dir.join("s.sock");
        drop(UnixListener::bind(&socket)?);
        owner_only(&socket)?;
        let first = std::fs::read_to_string(dir.join("s.sock.key"))?;
        owner_only(&socket)?;
        assert_ne!(std::fs::read_to_string(dir.join("s.sock.key"))?, first);
        remove(&socket)?;
        assert_eq!(std::fs::read_dir(&*dir)?.count(), 0);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_client_without_the_key_is_refused() -> R {
        let dir = TmpDir::new("channel", "refuse")?;
        let socket = dir.join("s.sock");
        let listener = UnixListener::bind(&socket)?;
        owner_only(&socket)?;
        let wrong = "x".repeat(64);
        for (sent, closed) in [("", true), ("", false), (wrong.as_str(), false)] {
            let mut client = UnixStream::connect(&socket)?;
            client.write_all(sent.as_bytes())?;
            let (mut server, _) = listener.accept()?;
            let open = (!closed).then_some(client);
            let refused = admit(&mut server, &socket).map_err(|e| e.kind());
            assert_eq!(
                refused,
                Err(io::ErrorKind::PermissionDenied),
                "{sent:?}, closed: {closed}"
            );
            drop(open);
        }
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn connect_fails_when_the_key_file_may_not_be_read() -> R {
        use std::process::Command;
        let dir = TmpDir::new("channel", "denied")?;
        let socket = dir.join("s.sock");
        let _listener = UnixListener::bind(&socket)?;
        owner_only(&socket)?;
        let who = Command::new("whoami.exe")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()?;
        let row = String::from_utf8_lossy(&who.stdout).into_owned();
        // The SID is the last quoted field.
        let sid = row.trim().trim_end_matches('"').rsplit('"').next().unwrap_or_default();
        let file = dir.join("s.sock.key");
        let mut deny = Command::new("icacls.exe");
        let deny = deny.arg(&file).arg("/deny").arg(format!("*{sid}:(R)")).output()?;
        assert!(deny.status.success());
        let connected = connect(&socket).map(drop).map_err(|e| e.kind());
        // Lift the deny entry before the assert, so that the folder can be removed.
        let reset = Command::new("icacls.exe").arg(&file).arg("/reset").output()?;
        assert!(reset.status.success());
        assert_eq!(connected, Err(io::ErrorKind::PermissionDenied));
        Ok(())
    }

    #[test]
    fn remove_leaves_nothing_and_may_be_repeated() -> R {
        let dir = TmpDir::new("channel", "remove")?;
        let socket = dir.join("s.sock");
        drop(UnixListener::bind(&socket)?);
        remove(&socket)?;
        assert_eq!(std::fs::read_dir(&*dir)?.count(), 0);
        remove(&socket)
    }
}
