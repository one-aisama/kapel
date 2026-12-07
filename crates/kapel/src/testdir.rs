//! Test-only temp folder guard that removes the folder when dropped.

use std::path::{Path, PathBuf};

pub(crate) struct TestDir(PathBuf);

impl TestDir {
    /// Makes `<temp>/<prefix>-<pid>-<name>`, emptied first so a stale run cannot leak in.
    pub(crate) fn new(prefix: &str, name: &str) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl std::ops::Deref for TestDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Writes an executable file through a child shell: a write handle held here could be
/// copied into another test's fork and make starting the file fail as "Text file busy".
#[cfg(unix)]
pub(crate) fn write_exec(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()?;
    // The pipe closes at the end of this statement, so `cat` sees the end of the text.
    let sent = child.stdin.take().map(|mut pipe| pipe.write_all(text.as_bytes()));
    let status = child.wait()?;
    sent.transpose()?;
    if !status.success() {
        return Err(std::io::Error::other(format!("writing {}: {status}", path.display())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_folder_is_empty_and_is_removed_on_drop() -> std::io::Result<()> {
        let first = TestDir::new("kapel-testdir", "empty")?;
        std::fs::write(first.join("file"), "x")?;
        let second = TestDir::new("kapel-testdir", "empty")?;
        let path = second.to_path_buf();
        assert!(path.is_dir() && !path.join("file").exists());
        drop(second);
        assert!(!path.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_written_program_starts_while_another_thread_spawns() -> std::io::Result<()> {
        use std::process::Command;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = TestDir::new("kapel-testdir", "exec")?;
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    drop(Command::new("true").status());
                }
            });
            let runs = (0..200).try_for_each(|n| {
                let program = dir.join(format!("p{n}.sh"));
                write_exec(&program, &format!("#!/bin/sh\nexit 0 # {n}\n"))?;
                let status = Command::new(&program).status()?;
                assert!(status.success(), "run {n}: {status}");
                Ok::<_, std::io::Error>(())
            });
            let installs = (0..50).try_for_each(|n| {
                let program = crate::standin::install(&dir, &format!("s{n}"), "exit\t0\n")?;
                let status = Command::new(&program).status()?;
                assert!(status.success(), "stand-in {n}: {status}");
                Ok(())
            });
            stop.store(true, Ordering::Relaxed);
            runs.and(installs)
        })
    }
}
