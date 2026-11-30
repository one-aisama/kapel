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
    // std has no socket type on Windows: a socket file is a reparse point that is not a link.
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        Ok(meta.file_attributes() & REPARSE_POINT != 0 && !meta.file_type().is_symlink())
    }
}

/// Lets only the owner reach the socket file at `path`: mode 0600.
#[cfg(unix)]
pub fn owner_only(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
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
}
