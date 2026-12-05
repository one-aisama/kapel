//! One attempt on a creation step, run on its own thread (R-109, R-010).

#![allow(dead_code, reason = "the step keeper uses this in a later unit")]

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use kapel_journal::Recorded;
use kapel_project::template::Step;

use crate::remoteclone::{RemoteRepo, core_git};
use crate::remotepull::pull_tree;
use crate::stepattempt::{Attempt, attempt, commit_folder};
use crate::wire_steps::StepEnv;

/// What the thread gives: the main tip and, unless nothing changed since a refusal, the outcome.
type Given = (Vec<u8>, Option<Attempt>);

/// The device mirror of a remote project: the device and the folder of the creation session on it.
pub(crate) type Mirror = Option<(Arc<RemoteRepo>, String)>;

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
                && let Err(error) = pull_tree(&remote, &from, &folder)
            {
                return (Vec::new(), Some(Attempt::Refused(error)));
            }
            // This commit shows whether the files changed since a refusal; the attempt reports its failure.
            drop(commit_folder(&folder));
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
}
