//! One attempt on a creation step, run on its own thread (R-109, R-010).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

use kapel_journal::Recorded;
use kapel_project::template::Step;

use crate::remoteclone::{RemoteRepo, core_git};
use crate::remotefetch::fetch_history;
use crate::remotepull::pull_tree;
use crate::stepattempt::{Attempt, attempt, commit_folder};
use crate::wire_steps::StepEnv;

/// What the thread gives: the main tip and, unless nothing changed since a refusal, the outcome.
type Given = (Vec<u8>, Option<Attempt>);

/// The device mirror of a remote project: the device and the folder of the creation session on it.
pub(crate) type Mirror = Option<(Arc<RemoteRepo>, String)>;

/// Brings the device folder into the core folder: an existing repository starts the core's main at its own tip and
/// its tree is not copied over it; a folder without history is copied as a tree (R-142, R-116).
pub(crate) fn pull_device(remote: &RemoteRepo, from: &str, folder: &Path) -> Result<(), String> {
    let known = remote.git(
        &["-C", from, "rev-parse", "--verify", "-q", "refs/heads/main^{commit}"],
        &[],
        b"",
    )?;
    let tip = String::from_utf8_lossy(&known.stdout).trim().to_string();
    // A tip already in the core's main only needs the tree; the history is bundled when the tip is new.
    let seen = known.code == 0 && core_git(folder, &["merge-base", "--is-ancestor", &tip, "HEAD"]).is_ok();
    if !seen && let Some(tip) = fetch_history(remote, from, folder, "main")? {
        core_git(folder, &["reset", "-q", &tip])?;
        return core_git(folder, &["checkout", "-q", "--", "."]).map(drop);
    }
    pull_tree(remote, from, folder)
}

/// An attempt of the session `number` that runs on its thread.
pub(crate) struct Running {
    pub(crate) number: String,
    pub(crate) step: Step,
    /// The owner words of the project at the start.
    pub(crate) words: usize,
    thread: JoinHandle<Given>,
}

impl Running {
    /// Starts an attempt on `step`; `refused` is the step, main tip and owner words of the last refused one.
    /// A `mirror` is pulled into `folder` first; a failed pull is a refused attempt.
    #[allow(clippy::too_many_arguments, reason = "each is one input of the attempt thread")]
    pub(crate) fn start(
        folder: PathBuf,
        env: Arc<StepEnv>,
        events: Vec<Recorded>,
        number: String,
        step: Step,
        words: usize,
        refused: Option<(Step, Vec<u8>, usize)>,
        mirror: Mirror,
    ) -> Running {
        let thread = std::thread::spawn(move || {
            if let Some((remote, from)) = mirror
                && let Err(error) = pull_device(&remote, &from, &folder)
            {
                return (Vec::new(), Some(Attempt::Refused(error)));
            }
            // This commit shows whether the files changed since a refusal; the attempt reports its failure.
            drop(commit_folder(&folder, &events));
            // Without a tip the attempt still runs and says what is wrong with the repository.
            let tip = core_git(&folder, &["rev-parse", "HEAD"]).unwrap_or_default();
            let same = refused == Some((step, tip.clone(), words));
            let outcome = (!same).then(|| attempt(&folder, &events, step, &env));
            (tip, outcome)
        });
        Running {
            number,
            step,
            words,
            thread,
        }
    }

    /// Whether `join` would return at once.
    pub(crate) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// Waits for the thread and gives what it found.
    pub(crate) fn join(self) -> Result<Given, String> {
        let joined = self.thread.join();
        joined.map_err(|_| "the step attempt thread failed".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use crate::wire_steps::tests::Dir;
    use kapel_runs::local::Limiter;
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn an_unwritten_step_is_tried_once_until_something_changes() -> Outcome {
        let dir = Dir::new("steprun")?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        std::fs::remove_file(dir.0.join(".kapel/template/description.toml"))?;
        let env = Arc::new(StepEnv {
            claude: "claude".into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(10),
        });
        let step = Step::Description;
        let run = |refused| {
            let (folder, env) = (dir.0.clone(), Arc::clone(&env));
            Running::start(folder, env, Vec::new(), "creation-1".into(), step, 0, refused, None).join()
        };
        let (tip, outcome) = run(None)?;
        assert!(matches!(outcome, Some(Attempt::NotWritten)), "{outcome:?}");
        assert!(!tip.is_empty());
        let (again, outcome) = run(Some((step, tip.clone(), 0)))?;
        assert_eq!(again, tip);
        assert!(outcome.is_none(), "{outcome:?}");
        Ok(())
    }

    /// Pulls a device folder with the file `a` (a repository when `repo`) into a core folder with its own commit.
    #[cfg(unix)]
    fn pulled(repo: bool) -> Result<(Fixture, PathBuf, PathBuf), Box<dyn std::error::Error>> {
        let fixture = Fixture::new("steprun-pull", LOCAL_SH);
        let (device, local) = (fixture.0.join("device"), fixture.0.join("local"));
        let commit = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "commit",
            "-q",
            "--no-gpg-sign",
        ];
        for (folder, name) in [(&device, "a"), (&local, "own")] {
            std::fs::create_dir_all(folder)?;
            std::fs::write(folder.join(name), name)?;
            if repo || folder == &local {
                core_git(folder, &["init", "-q", "-b", "main"])?;
                core_git(folder, &["add", name])?;
                core_git(folder, &[&commit[..], &["-m", name][..]].concat())?;
            }
        }
        pull_device(&fixture.remote(), &device.display().to_string(), &local)?;
        Ok((fixture, device, local))
    }

    #[test]
    #[cfg(unix)]
    fn an_existing_device_repository_keeps_its_commit_ids_in_the_core_main() -> Outcome {
        let (_fixture, device, local) = pulled(true)?;
        let head = |folder| core_git(folder, &["rev-parse", "HEAD"]);
        assert_eq!(head(&local)?, head(&device)?);
        assert!(local.join("a").is_file());
        assert_eq!(core_git(&local, &["rev-list", "--count", "HEAD"])?, b"1\n");
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn a_plain_device_folder_is_copied_as_before() -> Outcome {
        let (_fixture, _, local) = pulled(false)?;
        assert!(local.join("a").is_file() && local.join("own").is_file());
        assert_eq!(core_git(&local, &["rev-list", "--count", "HEAD"])?, b"1\n");
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn a_later_attempt_brings_uncommitted_files_and_keeps_the_commit_id() -> Outcome {
        let (fixture, device, local) = pulled(true)?;
        std::fs::write(device.join("late"), "late")?;
        pull_device(&fixture.remote(), &device.display().to_string(), &local)?;
        assert!(local.join("late").is_file());
        let tip = core_git(&device, &["rev-parse", "HEAD"])?;
        assert_eq!(core_git(&local, &["rev-parse", "HEAD"])?, tip);
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn a_subfolder_of_a_device_repository_is_copied_and_the_core_keeps_its_commit() -> Outcome {
        let (fixture, device, local) = pulled(false)?;
        let inner = device.join("inner");
        std::fs::create_dir_all(&inner)?;
        std::fs::write(inner.join("b"), "b")?;
        std::fs::write(device.join("c"), "c")?;
        core_git(&device, &["init", "-q", "-b", "main"])?;
        core_git(&device, &["add", "c", "inner"])?;
        let ident = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
        core_git(
            &device,
            &[&ident[..], &["commit", "-q", "--no-gpg-sign", "-m", "d"][..]].concat(),
        )?;
        let own = core_git(&local, &["rev-parse", "HEAD"])?;
        pull_device(&fixture.remote(), &inner.display().to_string(), &local)?;
        assert!(local.join("b").is_file());
        assert!(!local.join("c").exists());
        assert_eq!(core_git(&local, &["rev-parse", "HEAD"])?, own);
        Ok(())
    }
}
