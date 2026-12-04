//! The paths a handed-in commit changes, and the system checks that apply to them (R-145).

use std::path::Path;

use kapel_env::checkscope::read_scope;
use kapel_wire::systemchecks::SystemCheck;

use crate::remoteclone::core_git;

/// The paths that differ between `base` and `commit` of `repo`; `None` when they cannot be told.
pub fn changed(repo: &Path, base: &str, commit: &str) -> Option<Vec<String>> {
    // Plumbing without rename detection: a moved file is listed under its old path too.
    let diff = ["diff-tree", "-r", "-z", "--name-only", "--no-renames"];
    let range = ["--end-of-options", base, commit, "--"];
    let listed = core_git(repo, &[&diff[..], &range].concat()).ok()?;
    let text = String::from_utf8(listed).ok()?;
    Some(text.split_terminator('\0').map(str::to_owned).collect())
}

/// The checks to run on a change of `changed`: all of them when the paths cannot be told. A check
/// whose scope cannot be read stays.
pub fn applying(mut checks: Vec<SystemCheck>, changed: Option<&[String]>) -> Vec<SystemCheck> {
    if let Some(changed) = changed {
        let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
        checks.retain(|check| read_scope(&check.script).map_or(true, |scope| scope.applies_to(&changed)));
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reviews::Reviews;
    use crate::testdir::TestDir;

    /// Commits everything in `repo`; gives the new commit.
    fn commit(repo: &Path) -> Result<String, String> {
        let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        let unsigned = ["-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "c"];
        core_git(repo, &["add", "-A"])?;
        core_git(repo, &[&identity[..], &unsigned].concat())?;
        let tip = core_git(repo, &["rev-parse", "HEAD"])?;
        Ok(String::from_utf8_lossy(&tip).trim().to_string())
    }

    #[test]
    fn a_limited_check_runs_for_a_unit_that_touches_its_paths_and_not_for_another()
    -> Result<(), Box<dyn std::error::Error>> {
        let repo = TestDir::new("kapel-touched", "scope")?;
        core_git(&repo, &["init", "-q"])?;
        let base = commit(&repo)?;
        std::fs::create_dir(repo.join("web"))?;
        std::fs::write(repo.join("web/a.js"), "a")?;
        let web = commit(&repo)?;
        std::fs::write(repo.join("notes.txt"), "n")?;
        let notes = commit(&repo)?;
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", &web, &base);
        reviews.handed_in("U-2", &notes, &web);
        reviews.handed_in("U-3", &notes, "no-such-base");
        let changed = reviews.changed(&repo);
        let check = |id: &str, script: &str| SystemCheck {
            id: id.into(),
            script: script.into(),
        };
        let checks = vec![check("all", "true"), check("web", "#kapel paths: web\ntrue")];
        for (unit, want) in [
            ("U-1", &["all", "web"][..]),
            ("U-2", &["all"]),
            ("U-3", &["all", "web"]),
        ] {
            let got = applying(checks.clone(), changed.get(unit).map(Vec::as_slice));
            let ids: Vec<&str> = got.iter().map(|check| check.id.as_str()).collect();
            assert_eq!(ids, want, "{unit}");
        }
        Ok(())
    }
}
