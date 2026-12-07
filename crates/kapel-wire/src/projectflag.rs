//! Reads one boolean key of the project file as it stands at a base commit (R-157).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

/// Answers read at a full commit id, by repository, base and key: a commit never changes (R-055).
static KEPT: Mutex<BTreeMap<(PathBuf, String, String), bool>> = Mutex::new(BTreeMap::new());

/// True when `.kapel/project.toml` at `base` has the top-level boolean `key` set to true; a missing file or key is false.
pub fn project_flag(repo: &Path, base: &str, key: &str) -> bool {
    let full = matches!(base.len(), 40 | 64) && base.bytes().all(|b| b.is_ascii_hexdigit());
    let at = full.then(|| (repo.to_path_buf(), base.to_owned(), key.to_owned()));
    if let Some(at) = &at
        && let Ok(kept) = KEPT.lock()
        && let Some(answer) = kept.get(at)
    {
        return *answer;
    }
    let spec = format!("{base}:.kapel/project.toml");
    let shown = Command::new("git").arg("-C").arg(repo).args(["show", &spec]).output();
    let Ok(shown) = shown else {
        return false;
    };
    let text = String::from_utf8_lossy(&shown.stdout);
    if !shown.status.success() {
        return false;
    }
    let answer = text
        .parse::<toml::Table>()
        .is_ok_and(|table| table.get(key).and_then(toml::Value::as_bool) == Some(true));
    if let Some(at) = at
        && let Ok(mut kept) = KEPT.lock()
    {
        kept.insert(at, answer);
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn git(repo: &Path, args: &[&str]) -> std::io::Result<()> {
        let done = Command::new("git").arg("-C").arg(repo).args(args).output()?;
        done.status
            .success()
            .then_some(())
            .ok_or_else(|| std::io::Error::other("git failed"))
    }

    #[test]
    fn only_a_boolean_key_that_is_true_in_the_file_at_the_base_counts() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectflag", "flags")?;
        git(&dir, &["init", "-q"])?;
        assert!(!project_flag(&dir, "HEAD", "user_interface"));
        std::fs::create_dir(dir.join(".kapel"))?;
        let text = "user_interface = true\nother = true\nname = \"x\"\nno = false\n[t]\nnested = true\n";
        std::fs::write(dir.join(".kapel/project.toml"), text)?;
        git(&dir, &["add", "-A"])?;
        git(
            &dir,
            &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "p"],
        )?;
        for (key, want) in [
            ("user_interface", true),
            ("other", true),
            ("no", false),
            ("name", false),
        ] {
            assert_eq!(project_flag(&dir, "HEAD", key), want, "{key}");
        }
        assert!(!project_flag(&dir, "HEAD", "nested") && !project_flag(&dir, "nope", "other"));
        Ok(())
    }

    #[test]
    fn only_a_successful_read_at_a_full_commit_id_is_kept() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("projectflag", "kept")?;
        git(&dir, &["init", "-q"])?;
        std::fs::create_dir(dir.join(".kapel"))?;
        std::fs::write(dir.join(".kapel/project.toml"), "on = true\n")?;
        git(&dir, &["add", "-A"])?;
        let commit = ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "p"];
        git(&dir, &commit)?;
        let head = Command::new("git")
            .arg("-C")
            .arg(&*dir)
            .args(["rev-parse", "HEAD"])
            .output()?;
        let id = String::from_utf8(head.stdout)?.trim().to_owned();
        let (real, away) = (dir.join(".git"), dir.join("away"));
        std::fs::rename(&real, &away)?;
        assert!(!project_flag(&dir, &id, "on"));
        std::fs::rename(&away, &real)?;
        assert!(project_flag(&dir, &id, "on") && project_flag(&dir, "HEAD", "on"));
        std::fs::rename(&real, &away)?;
        assert!(project_flag(&dir, &id, "on"));
        assert!(!project_flag(&dir, "HEAD", "on"));
        Ok(())
    }
}
