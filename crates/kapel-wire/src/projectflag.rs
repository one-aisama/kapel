//! Reads one boolean key of the project file as it stands at a base commit (R-157).

use std::path::Path;
use std::process::Command;

/// True when `.kapel/project.toml` at `base` has the top-level boolean `key` set to true; a missing file or key is false.
pub fn project_flag(repo: &Path, base: &str, key: &str) -> bool {
    let spec = format!("{base}:.kapel/project.toml");
    let shown = Command::new("git").arg("-C").arg(repo).args(["show", &spec]).output();
    let Ok(shown) = shown else {
        return false;
    };
    let text = String::from_utf8_lossy(&shown.stdout);
    shown.status.success()
        && text
            .parse::<toml::Table>()
            .is_ok_and(|table| table.get(key).and_then(toml::Value::as_bool) == Some(true))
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
}
