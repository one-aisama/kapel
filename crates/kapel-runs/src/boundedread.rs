//! The one read of a manifest or lock file of a project: a plain file of at most 4 MiB, never a part of one (R-077).

use std::fs::{self, File};
use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

/// The most bytes of a manifest or a lock file.
pub const MAX_BYTES: u64 = 4 << 20;

/// The bytes of the file at `path`; a link, anything but a plain file and a larger file are errors that name it.
pub fn read(path: &Path) -> Result<Vec<u8>> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(Error::other(format!("{name} is not a plain file")));
    }
    let mut bytes = Vec::new();
    File::open(path)?.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Error::other(format!("{name} is larger than 4 MiB")));
    }
    Ok(bytes)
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
}
