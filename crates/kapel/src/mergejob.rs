//! The merge of a queued unit, prepared and checked in its own thread (R-041, R-076, R-077).

use std::path::PathBuf;
use std::thread::JoinHandle;

use kapel_gate::steps::Gate;
use kapel_runs::local::{Limiter, Step, run_gate};
use kapel_wire::mergerun::{MapTree, MergeRunError, Prepared, prepare_merge, remove_merge_folder};

/// What to merge: `change` is the unit commit held in the queue entry, `folder` a path that was
/// never used.
pub struct MergeAsk {
    pub repo: PathBuf,
    pub folder: PathBuf,
    pub main_branch: String,
    pub unit: String,
    pub change: String,
    pub code_map: Option<PathBuf>,
}

/// What the thread found; `old` is the main branch commit the merge started from.
pub enum Checked {
    Conflict {
        old: String,
    },
    Merged {
        old: String,
        new: String,
        tree: MapTree,
        gate: Gate,
    },
}

/// The ask with what the thread found, or why it found nothing.
pub struct Ran {
    pub ask: MergeAsk,
    pub result: Result<Checked, String>,
}

/// Merges and runs `steps` on the merged tree in a new thread. The queue, the journal and the
/// main branch are left to the caller: the core cannot be sent into a thread.
pub fn spawn_merge(ask: MergeAsk, steps: Vec<Step>, limiter: Limiter) -> JoinHandle<Ran> {
    std::thread::spawn(move || {
        let result = check(&ask, &steps, &limiter).map_err(|error| error.to_string());
        Ran { ask, result }
    })
}

/// Prepares and checks the merge, and removes the merge folder if this run made it.
fn check(ask: &MergeAsk, steps: &[Step], limiter: &Limiter) -> Result<Checked, MergeRunError> {
    let prepared = prepare_merge(&ask.repo, &ask.folder, &ask.main_branch, &ask.unit);
    let checked = match prepared {
        // Refused before any folder was made: what is at that path is not this run's.
        Err(error @ (MergeRunError::BadName(_) | MergeRunError::FolderExists)) => return Err(error),
        prepared => prepared.and_then(|prepared| match prepared {
            Prepared::Conflict { old } => Ok(Checked::Conflict { old }),
            Prepared::Merged { old, new } => {
                // Read before the gate: nothing the gate writes can freshen a stale map.
                let tree = MapTree::read(&ask.folder, ask.code_map.as_deref())?;
                let gate = run_gate(&ask.folder, steps, limiter);
                Ok(Checked::Merged { old, new, tree, gate })
            }
        }),
    };
    // A failed removal must not hide how the merge ended.
    remove_merge_folder(&ask.repo, &ask.folder).ok();
    checked
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use kapel_model::RunOutcome;
    use std::error::Error;
    use std::fs;
    use std::process::Command;

    type Outcome = Result<(), Box<dyn Error>>;

    /// A temp folder with a repository `repo` on `main` and a branch `unit/U-1` that adds
    /// `unit_file`, while `main` adds `shared`; removed on drop.
    struct Temp(PathBuf);

    impl Temp {
        fn forked(label: &str, unit_file: &str) -> Result<Self, Box<dyn Error>> {
            let name = format!("kapel-mergejob-{}-{label}", std::process::id());
            let temp = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(temp.0.join("repo"))?;
            temp.git(&["init", "-q"])?;
            temp.git(&["symbolic-ref", "HEAD", "refs/heads/main"])?;
            temp.commit("start")?;
            temp.git(&["checkout", "-q", "-b", "unit/U-1"])?;
            temp.commit(unit_file)?;
            temp.git(&["checkout", "-q", "main"])?;
            temp.commit("shared")?;
            Ok(temp)
        }

        /// Commits `file` with a content that differs between branches.
        fn commit(&self, file: &str) -> Outcome {
            let branch = self.git(&["symbolic-ref", "HEAD"])?;
            fs::write(self.0.join("repo").join(file), branch)?;
            self.git(&["add", file])?;
            self.git(&["commit", "-q", "-m", file])?;
            Ok(())
        }

        fn git(&self, args: &[&str]) -> Result<String, Box<dyn Error>> {
            let output = Command::new("git")
                .arg("-C")
                .arg(self.0.join("repo"))
                .args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"])
                .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
                .args(args)
                .output()?;
            assert!(output.status.success(), "git {args:?}");
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        }

        /// Merges `U-1` in the folder `merge` with one step that needs both sides of the merge.
        fn merge(&self) -> Result<Ran, Box<dyn Error>> {
            let ask = MergeAsk {
                repo: self.0.join("repo"),
                folder: self.0.join("merge"),
                main_branch: "main".to_owned(),
                unit: "U-1".to_owned(),
                change: self.git(&["rev-parse", "unit/U-1"])?,
                code_map: None,
            };
            let step = Step {
                name: "both".to_owned(),
                run: "test -f unit.rs && test -f shared".to_owned(),
                heavy: false,
                timeout_secs: 30,
            };
            let thread = spawn_merge(ask, vec![step], Limiter::default());
            thread.join().map_err(|_| "the merge thread panicked".into())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_clean_merge_is_checked_and_main_stays() -> Outcome {
        let temp = Temp::forked("clean", "unit.rs")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let Checked::Merged { old, new, gate, .. } = temp.merge()?.result? else {
            return Err("expected a merge".into());
        };
        assert_eq!(old, main);
        assert_ne!(new, old);
        assert_eq!(gate.outcome(), RunOutcome::Green);
        assert_eq!(temp.git(&["rev-parse", "main"])?, main);
        assert!(!temp.0.join("merge").exists());
        Ok(())
    }

    #[test]
    fn a_conflicting_branch_is_a_conflict() -> Outcome {
        let temp = Temp::forked("conflict", "shared")?;
        let main = temp.git(&["rev-parse", "main"])?;
        let result = temp.merge()?.result?;
        assert!(matches!(result, Checked::Conflict { old } if old == main));
        assert!(!temp.0.join("merge").exists());
        Ok(())
    }

    #[test]
    fn a_folder_that_exists_is_an_error_and_is_kept() -> Outcome {
        let temp = Temp::forked("taken", "unit.rs")?;
        fs::create_dir(temp.0.join("merge"))?;
        fs::write(temp.0.join("merge/kept"), "")?;
        assert!(temp.merge()?.result.is_err());
        assert!(temp.0.join("merge/kept").exists());
        Ok(())
    }
}
