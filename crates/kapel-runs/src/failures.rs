//! Counter of prepare failures in a row on the same manifest and lock (R-077).

use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

/// The failure in a row, on one fingerprint, from which a failed prepare is red.
pub const RED_AFTER: u32 = 3;

/// 16 hex digits of 64-bit FNV-1a over the manifest and the lock of `folder`.
/// A file that cannot be read counts as absent.
pub fn fingerprint(folder: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for name in ["Cargo.toml", "Cargo.lock"] {
        match fs::read(folder.join(name)) {
            Ok(bytes) => {
                feed(b"+");
                feed(&(bytes.len() as u64).to_le_bytes());
                feed(&bytes);
            }
            Err(_) => feed(b"-"),
        }
    }
    format!("{hash:016x}")
}

/// Counts one more failure on `fingerprint` in `file` and returns the count in a row.
pub fn record_failure(file: &Path, fingerprint: &str) -> io::Result<u32> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        // Invalid data is text that is not UTF-8.
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => String::new(),
        Err(error) => return Err(error),
    };
    let previous = text
        .trim_end()
        .split_once(' ')
        .filter(|(stored, _)| *stored == fingerprint)
        .and_then(|(_, count)| count.parse::<u32>().ok());
    let count = previous.unwrap_or(0).saturating_add(1);
    fs::write(file, format!("{fingerprint} {count}\n"))?;
    Ok(count)
}

/// Ends the row of failures by removing `file`; a missing file is fine.
pub fn clear(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Temp(PathBuf);

    impl Temp {
        fn new(test: &str) -> io::Result<Self> {
            let name = format!("kapel-failures-{}-{test}", std::process::id());
            let root = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(&root.0)?;
            Ok(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn counts_failures_in_a_row() -> io::Result<()> {
        let temp = Temp::new("row")?;
        let file = temp.0.join("count");
        for expected in 1..=4 {
            assert_eq!(record_failure(&file, "aa")?, expected);
        }
        Ok(())
    }

    #[test]
    fn another_fingerprint_clear_and_garbage_restart() -> io::Result<()> {
        let temp = Temp::new("restart")?;
        let file = temp.0.join("count");
        record_failure(&file, "aa")?;
        record_failure(&file, "aa")?;
        assert_eq!(record_failure(&file, "bb")?, 1);
        record_failure(&file, "bb")?;
        clear(&file)?;
        assert!(!file.exists());
        clear(&file)?;
        assert_eq!(record_failure(&file, "bb")?, 1);
        for garbage in [&b"garbage"[..], b"bb many", b"\xff\xfe"] {
            fs::write(&file, garbage)?;
            assert_eq!(record_failure(&file, "bb")?, 1);
            assert_eq!(fs::read_to_string(&file)?, "bb 1\n");
        }
        Ok(())
    }

    #[test]
    fn fingerprint_follows_manifest_and_lock() -> io::Result<()> {
        let temp = Temp::new("print")?;
        let print = |manifest: &str, lock: Option<&str>| -> io::Result<String> {
            fs::write(temp.0.join("Cargo.toml"), manifest)?;
            match lock {
                Some(lock) => fs::write(temp.0.join("Cargo.lock"), lock)?,
                None => clear(&temp.0.join("Cargo.lock"))?,
            }
            Ok(fingerprint(&temp.0))
        };
        let base = print("ab", Some("c"))?;
        assert_eq!(base.len(), 16);
        assert!(base.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(print("ab", Some("c"))?, base);
        assert_ne!(print("xb", Some("c"))?, base);
        assert_ne!(print("ab", Some("x"))?, base);
        assert_ne!(print("a", Some("bc"))?, base);
        assert_ne!(print("ab", None)?, print("ab", Some(""))?);
        Ok(())
    }
}
