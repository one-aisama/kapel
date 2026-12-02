//! The revert of a guilty merge, made and checked in a fresh clone (R-079, R-041).

use std::path::Path;
use std::process::Command;
use std::thread::JoinHandle;

use crate::mergejob::{Checked, MergeAsk, Ran, check};
use kapel_model::RunOutcome;
use kapel_runs::local::{Limiter, Step};

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut git = Command::new("git");
    git.arg("-C")
        .arg(dir)
        .args(["-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false"]);
    git.args(["-c", "user.name=Kapel", "-c", "user.email=kapel@localhost"]);
    let output = git.args(args).output().map_err(|error| error.to_string())?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_owned();
    if output.status.success() {
        return Ok(text(&output.stdout));
    }
    Err(format!("git {args:?} failed: {}", text(&output.stderr)))
}

/// Reverts the merge commit `guilty` in a fresh clone of the main tip, fetches the branch
/// `unit/<unit>-rollback` into the repository and checks its merge with `steps`. A conflict, a red
/// gate or a gate with no result is an error result, never a pass.
pub fn spawn_rollback(
    mut ask: MergeAsk,
    unit: &str,
    guilty: &str,
    steps: Vec<Step>,
    limiter: Limiter,
) -> JoinHandle<Ran> {
    let (unit, guilty) = (unit.to_owned(), guilty.to_owned());
    std::thread::spawn(move || {
        let branch = format!("unit/{unit}-rollback");
        let mut clone = ask.folder.clone().into_os_string();
        clone.push("-clone");
        let clone = Path::new(&clone);
        let revert = || -> Result<String, String> {
            let (source, target) = (ask.repo.to_string_lossy(), clone.to_string_lossy());
            git(&ask.repo, &["clone", "-q", "-b", &ask.main_branch, &source, &target])?;
            git(clone, &["checkout", "-q", "-b", &branch])?;
            git(clone, &["revert", "--no-edit", "-m", "1", &guilty])?;
            let change = git(clone, &["rev-parse", "HEAD"])?;
            let refspec = format!("{branch}:refs/heads/{branch}");
            git(&ask.repo, &["fetch", "-q", "-f", &target, &refspec])?;
            Ok(change)
        };
        let reverted = revert();
        drop(std::fs::remove_dir_all(clone));
        ask.unit = format!("{unit}-rollback");
        let result = reverted.and_then(|change| {
            ask.change = change;
            match check(&ask, &steps, &limiter).map_err(|error| error.to_string())? {
                Checked::Conflict { .. } => Err("the revert conflicts with main".to_owned()),
                Checked::Merged { gate, .. } if gate.outcome() != RunOutcome::Green => {
                    Err("the merge gate is red or gave no result".to_owned())
                }
                merged => Ok(merged),
            }
        });
        Ran { ask, result }
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::mergejob::tests::Temp;
    use std::error::Error;

    /// Merges `U-1` into main, optionally edits its file on main, then reverts the merge with the gate step `test`.
    fn rollback(label: &str, edit: bool, test: &str) -> Result<Ran, Box<dyn Error>> {
        let temp = Temp::forked(label, "unit.rs")?;
        temp.git(&["merge", "--no-ff", "-q", "-m", "Merge U-1", "unit/U-1"])?;
        let guilty = temp.git(&["rev-parse", "main"])?;
        if edit {
            std::fs::write(temp.0.join("repo/unit.rs"), "edited")?;
            temp.git(&["commit", "-q", "-am", "edit"])?;
        }
        let ask = MergeAsk {
            project: "demo".to_owned(),
            repo: temp.0.join("repo"),
            folder: temp.0.join("merge"),
            main_branch: "main".to_owned(),
            env_version: "1".to_owned(),
            unit: String::new(),
            change: guilty.clone(),
            code_map: None,
        };
        let step = Step {
            name: "gone".to_owned(),
            run: test.to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let ran = spawn_rollback(ask, "U-1", &guilty, vec![step], Limiter::default()).join();
        ran.map_err(|_| "the thread panicked".into())
    }

    #[test]
    fn a_green_revert_gives_a_checked_result() -> Result<(), Box<dyn Error>> {
        let ran = rollback("rb-green", false, "test ! -f unit.rs")?;
        assert!(matches!(ran.result, Ok(Checked::Merged { .. })));
        assert_eq!(ran.ask.unit, "U-1-rollback");
        Ok(())
    }

    #[test]
    fn a_red_revert_and_a_conflict_give_errors() -> Result<(), Box<dyn Error>> {
        assert!(rollback("rb-red", false, "test -f unit.rs")?.result.is_err());
        assert!(rollback("rb-conflict", true, "true")?.result.is_err());
        Ok(())
    }
}
