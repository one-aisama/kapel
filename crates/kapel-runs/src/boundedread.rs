//! The one read of a manifest or lock file of a project: a plain file of at most 4 MiB, never a part of one (R-077).

use std::fs::{self, File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

/// The most bytes of a manifest or a lock file.
pub const MAX_BYTES: u64 = 4 << 20;

/// The bytes of the file at `path`; a link, anything but a plain file and a larger file are errors that name it.
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut bytes = Vec::new();
    open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::other(format!("{name} is larger than 4 MiB")));
    }
    Ok(bytes)
}

/// The plain file at `path` itself, opened: what the handle holds is judged, so nothing put there in between is read.
fn open(path: &Path) -> Result<File> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let refused = || Error::other(format!("{name} is not a plain file"));
    let file = match unfollowed().open(path) {
        Ok(file) => file,
        Err(_) if fs::symlink_metadata(path).is_ok_and(|found| !found.is_file()) => return Err(refused()),
        Err(error) => return Err(error),
    };
    if !file.metadata()?.is_file() {
        return Err(refused());
    }
    Ok(file)
}

#[cfg(unix)]
fn unfollowed() -> OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = OpenOptions::new();
    // Non-blocking: the open of a named pipe without a writer would wait for one.
    options.read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    options
}

#[cfg(windows)]
fn unfollowed() -> OpenOptions {
    use std::os::windows::fs::OpenOptionsExt;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut options = OpenOptions::new();
    options.read(true).custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS);
    options
}

pub fn read_text(path: &Path) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|error| Error::new(ErrorKind::InvalidData, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_file_up_to_the_limit_is_read_and_a_larger_one_is_an_error_naming_it() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kapel-boundedread-{}", std::process::id()));
        fs::create_dir_all(dir.join("folder"))?;
        let path = dir.join("uv.lock");
        fs::write(&path, vec![b'a'; MAX_BYTES as usize])?;
        assert_eq!(read(&path)?.len() as u64, MAX_BYTES);
        fs::write(&path, vec![b'a'; MAX_BYTES as usize + 1])?;
        let large = read(&path).err().map(|error| error.to_string());
        assert_eq!(large.as_deref(), Some("uv.lock is larger than 4 MiB"));
        assert!(read(&dir.join("folder")).is_err());
        assert!(read(&dir.join("none")).is_err_and(|error| error.kind() == ErrorKind::NotFound));
        fs::remove_dir_all(dir)
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_refused_even_to_a_plain_file_outside_the_folder() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kapel-boundedread-{}-link", std::process::id()));
        fs::create_dir_all(dir.join("project"))?;
        fs::write(dir.join("outside"), "secret")?;
        std::os::unix::fs::symlink(dir.join("outside"), dir.join("project/pyproject.toml"))?;
        let refused = read_text(&dir.join("project/pyproject.toml"));
        let why = refused.err().map(|error| error.to_string());
        assert_eq!(why.as_deref(), Some("pyproject.toml is not a plain file"));
        fs::remove_dir_all(dir)
    }

    #[cfg(unix)]
    #[test]
    fn the_open_itself_follows_no_link_and_waits_for_no_pipe() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("kapel-boundedread-{}-open", std::process::id()));
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("outside"), "secret")?;
        std::os::unix::fs::symlink(dir.join("outside"), dir.join("uv.lock"))?;
        assert!(
            std::process::Command::new("mkfifo")
                .arg(dir.join("tox.ini"))
                .status()?
                .success()
        );
        for name in ["uv.lock", "tox.ini"] {
            let why = open(&dir.join(name)).err().map(|error| error.to_string());
            assert_eq!(why, Some(format!("{name} is not a plain file")));
        }
        fs::remove_dir_all(dir)
    }
}
