//! Tells whether a commit range changes the plan file, which only the center may do (R-031).

use std::path::Path;

use crate::remoteclone::core_git;

/// Whether `base..commit` of `repo` changes, deletes or renames the file `plan`, relative to `repo`.
pub fn changes_plan(repo: &Path, base: &str, commit: &str, plan: &str) -> Result<bool, String> {
    // Without rename detection a moved plan is listed under its old path too.
    let diff = ["diff", "--name-only", "--no-renames", base, commit, "--", plan];
    let listed = core_git(repo, &[&["--literal-pathspecs"][..], &diff].concat())?;
    Ok(!listed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    /// Runs git in `repo`, then commits everything; gives the new commit.
    fn commit_after(repo: &Path, args: &[&str]) -> Result<String, String> {
        let identity = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        core_git(repo, args)?;
        core_git(repo, &["add", "-A"])?;
        core_git(
            repo,
            &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "c"]].concat(),
        )?;
        let tip = core_git(repo, &["rev-parse", "HEAD"])?;
        Ok(String::from_utf8_lossy(&tip).trim().to_string())
    }

    #[test]
    fn a_changed_renamed_or_deleted_plan_counts_and_an_untouched_one_does_not() -> Result<(), Box<dyn std::error::Error>>
    {
        let repo = TestDir::new("kapel-planguard", "range")?;
        std::fs::write(repo.join("plan.toml"), "wave = 1\n")?;
        let base = commit_after(&repo, &["init", "-q"])?;
        std::fs::write(repo.join("other.txt"), "x")?;
        let untouched = commit_after(&repo, &["status"])?;
        assert_eq!(changes_plan(&repo, &base, &untouched, "plan.toml"), Ok(false));
        std::fs::write(repo.join("plan.toml"), "wave = 2\n")?;
        let changed = commit_after(&repo, &["status"])?;
        assert_eq!(changes_plan(&repo, &base, &changed, "plan.toml"), Ok(true));
        let renamed = commit_after(&repo, &["mv", "plan.toml", "moved.toml"])?;
        assert_eq!(changes_plan(&repo, &changed, &renamed, "plan.toml"), Ok(true));
        let deleted = commit_after(&repo, &["rm", "-q", "moved.toml"])?;
        assert_eq!(changes_plan(&repo, &renamed, &deleted, "moved.toml"), Ok(true));
        Ok(())
    }
}
