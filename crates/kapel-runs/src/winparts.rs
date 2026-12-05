//! The pieces of the owner side of a Windows gate step: credential text, account SID, run folder, runner wait (R-077, R-133, R-053).

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The bytes of a base64 text with its padding; a byte order mark and outer white space are skipped.
pub fn decode_base64(text: &str) -> Option<Vec<u8>> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text = text.trim_start_matches('\u{feff}').trim();
    let data = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4) || text.len() - data.len() > 2 {
        return None;
    }
    let (mut bytes, mut bits, mut count) = (Vec::new(), 0u32, 0);
    for digit in data.bytes() {
        let value = DIGITS.iter().position(|known| *known == digit)?;
        bits = (bits << 6 | value as u32) & 0xffff;
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
        }
    }
    Some(bytes)
}

/// The SID of a local account, asked of Windows through PowerShell; the name goes in a variable, not in the script.
#[cfg(windows)]
pub fn account_sid(system_root: &Path, user: &str) -> io::Result<String> {
    use std::os::windows::process::CommandExt;

    const NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = "[System.Security.Principal.NTAccount]::new($env:COMPUTERNAME, $env:KAPEL_GATE_USER)\
                          .Translate([System.Security.Principal.SecurityIdentifier]).Value";
    let tool = system_root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let out = std::process::Command::new(tool)
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("KAPEL_GATE_USER", user)
        .creation_flags(NO_WINDOW)
        .output()?;
    let sid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || !sid.starts_with("S-1-") {
        return Err(io::Error::other("the SID of the account is not found"));
    }
    Ok(sid)
}

/// A run folder; dropping it removes it.
#[derive(Debug)]
pub struct RunFolder(PathBuf);

impl RunFolder {
    /// Creates the new folder `run-<name>` under `work_root` with `temp`, `profile`, `result` and a copy of `runner`.
    pub fn create(work_root: &Path, name: &str, runner: &Path) -> io::Result<RunFolder> {
        let path = work_root.join(format!("run-{name}"));
        std::fs::create_dir(&path)?;
        // From here on a failure removes the folder.
        let run = RunFolder(path);
        for inner in ["temp", "profile", "result"] {
            std::fs::create_dir(run.0.join(inner))?;
        }
        std::fs::copy(runner, run.runner())?;
        Ok(run)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// The copy of the runner program.
    pub fn runner(&self) -> PathBuf {
        self.0.join("runner.exe")
    }
}

impl Drop for RunFolder {
    fn drop(&mut self) {
        // The processes of a terminated runner may hold files for a moment.
        for _ in 0..100 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                // A folder that is already gone needs nothing more; a lost inner entry is retried.
                Err(error) if error.kind() == io::ErrorKind::NotFound && matches!(self.0.try_exists(), Ok(false)) => {
                    return;
                }
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        kapel_journal::corelog::line(format_args!("run folder not removed: {}", self.0.display()));
    }
}

/// Waits for a started runner until it ends, `cancel` is set or the step limit plus 60 seconds pass; a runner
/// still there is then terminated, and its job ends the step. True when the runner ended by itself.
#[cfg(windows)]
pub fn wait_runner(
    runner: &kapel_winsandbox::logon::Runner,
    limit_secs: u64,
    cancel: &std::sync::atomic::AtomicBool,
) -> io::Result<bool> {
    use kapel_winsandbox::spawn::Outcome;
    use std::sync::atomic::Ordering;

    let backstop = Duration::from_secs(limit_secs.saturating_add(60));
    let begun = std::time::Instant::now();
    while !cancel.load(Ordering::Relaxed) && begun.elapsed() < backstop && matches!(runner.poll(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(matches!(runner.wait(Duration::ZERO)?, Outcome::Exited(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_decoded_and_other_texts_are_refused() {
        for (text, plain) in [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("\u{feff}Zm9vYmFy\r\n", "foobar"),
        ] {
            assert_eq!(decode_base64(text), Some(plain.as_bytes().to_vec()), "{text:?}");
        }
        assert_eq!(decode_base64("+/8A"), Some(vec![0xfb, 0xff, 0]));
        for bad in ["Zg", "Z===", "Zg=a", "Zm9v!mFy", "Zm9 YmFy"] {
            assert_eq!(decode_base64(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_run_folder_holds_its_parts_and_is_removed_on_drop() -> io::Result<()> {
        let work = std::env::temp_dir().join(format!("kapel-winparts-{}", std::process::id()));
        std::fs::create_dir_all(&work)?;
        let program = std::env::current_exe()?;
        let run = RunFolder::create(&work, "one", &program)?;
        for inner in ["temp", "profile", "result"] {
            assert!(run.path().join(inner).is_dir(), "{inner}");
        }
        assert!(run.runner().is_file());
        // An existing folder is not taken over, and a failed copy leaves nothing behind.
        assert!(RunFolder::create(&work, "one", &program).is_err());
        assert!(run.runner().is_file());
        assert!(RunFolder::create(&work, "two", &work.join("missing")).is_err());
        drop(run);
        assert_eq!(std::fs::read_dir(&work)?.count(), 0);
        std::fs::remove_dir(work)
    }

    #[test]
    fn dropping_a_guard_of_a_removed_folder_returns_at_once() -> io::Result<()> {
        let work = std::env::temp_dir().join(format!("kapel-winparts-gone-{}", std::process::id()));
        std::fs::create_dir_all(&work)?;
        let run = RunFolder::create(&work, "gone", &std::env::current_exe()?)?;
        std::fs::remove_dir_all(run.path())?;
        let begun = std::time::Instant::now();
        drop(run);
        // Retrying would take about ten seconds.
        assert!(begun.elapsed() < Duration::from_secs(5), "{:?}", begun.elapsed());
        std::fs::remove_dir(work)
    }

    #[cfg(windows)]
    #[test]
    fn the_sid_of_the_current_user_is_found() -> io::Result<()> {
        let root = std::env::var("SystemRoot").map_err(io::Error::other)?;
        let user = std::env::var("USERNAME").map_err(io::Error::other)?;
        let own = kapel_winsandbox::sid::Sid::current_user()?.to_text()?;
        assert_eq!(account_sid(Path::new(&root), &user)?, own);
        Ok(())
    }
}
