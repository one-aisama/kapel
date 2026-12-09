//! Finds the guilty merge of a red snapshot by bisection over full runs (R-079).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;

use kapel_journal::Recorded;
use kapel_merge::bisect::{BisectError, Guilty, Merge, Verdict, find_guilty};
use kapel_model::RunOutcome;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_runs::local::Limiter;
use kapel_wire::fullrun::Merge as Journaled;

use crate::fullrunjob::{full_steps, spawn_full_run};
use crate::fullrunner::{RemoteTry, spawn_remote_try};
use crate::gatejob::FromJournal;
use crate::remoteclone::RemoteRepo;
use crate::suite::Suites;

/// Bisects the merges since the last green snapshot on a thread of its own. The steps of every
/// prefix are computed here, before the thread starts: it gets no core. A prefix is probed on the
/// merge commit of its last merge, less the merges rolled back after it, with the checks of its units only.
/// A probe that waits for a busy limiter sets `waited`. With a `place` every probe runs its steps on that
/// device, from its clone here (R-064).
#[allow(clippy::too_many_arguments, reason = "each is one input of the thread")]
pub fn spawn_bisect(
    repo: PathBuf,
    folder: PathBuf,
    since_green: &[(Journaled, Vec<String>)],
    project: &LocalProject,
    plan: &PlanFile,
    events: &[Recorded],
    limiter: &Limiter,
    waited: Arc<AtomicBool>,
    place: Option<Arc<RemoteRepo>>,
) -> JoinHandle<Result<Guilty, BisectError>> {
    let merges: Vec<Merge> = since_green
        .iter()
        .map(|((unit, change, _), _)| Merge {
            unit: unit.clone(),
            change: change.clone(),
        })
        .collect();
    let units: Vec<String> = merges.iter().map(|merge| merge.unit.clone()).collect();
    let steps: Vec<_> = (1..=units.len())
        .map(|count| full_steps(project, plan, &units[..count], events))
        .collect();
    let suites = Suites::of(project, events);
    let reverts: Vec<Vec<String>> = since_green.iter().map(|(_, reverts)| reverts.clone()).collect();
    let (limiter, name) = (limiter.clone(), project.name.clone());
    std::thread::spawn(move || {
        find_guilty(&merges, |prefix| {
            let Some(head) = prefix.last() else {
                return Verdict::NoResult;
            };
            let (repo, folder, head) = (repo.clone(), folder.clone(), head.clone());
            let (reverts, steps) = (reverts[prefix.len() - 1].clone(), steps[prefix.len() - 1].clone());
            let (limiter, project, waited) = (limiter.clone(), name.clone(), Arc::clone(&waited));
            let run = match &place {
                Some(remote) => {
                    let ask = RemoteTry {
                        repo,
                        folder,
                        head,
                        reverts,
                        project,
                        unit: "bisect".to_owned(),
                    };
                    spawn_remote_try(
                        Arc::clone(remote),
                        ask,
                        steps,
                        limiter,
                        waited,
                        (suites.clone(), FromJournal::default()),
                    )
                }
                None => spawn_full_run(
                    repo,
                    folder,
                    head,
                    reverts,
                    steps,
                    limiter,
                    project,
                    waited,
                    suites.clone(),
                ),
            };
            match run.join().map(|run| run.gate.outcome()) {
                Ok(RunOutcome::Green) => Verdict::Green,
                Ok(RunOutcome::Red) => Verdict::Red,
                Ok(RunOutcome::NoResult) | Err(_) => Verdict::NoResult,
            }
        })
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use kapel_plan::parse_plan;
    use kapel_project::localproject::parse_project;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const PROJECT: &str = r#"
        name = "demo"
        plan = "plan.toml"
        requirements = "requirements.md"
        main_branch = "main"
        units_folder = "units"
        required_systems = ["linux"]
        env_version = "1"
        roles = { executor = { model = "a", effort = "medium" }, reviewer = { model = "b", effort = "high" } }
    "#;

    fn unit(id: &str, check: &str) -> String {
        format!(
            "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"{check}\"\n"
        )
    }

    fn bisect(first_check: &str, spoil_last: bool) -> Outcome2 {
        let temp = std::env::temp_dir().join(format!(
            "kapel-bisect-{}-{first_check}-{spoil_last}",
            std::process::id()
        ));
        let repo = temp.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = |args: &[&str]| -> Result<String, Box<dyn std::error::Error>> {
            let out = std::process::Command::new("git")
                .args([
                    "-C",
                    &repo.to_string_lossy(),
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                ])
                .args(args)
                .output()?;
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
        };
        git(&["init", "-q"])?;
        let mut merges = Vec::new();
        for (id, file) in [("U-1", "a.txt"), ("U-2", "a.txt"), ("U-3", "c.txt")] {
            if id == "U-2" {
                git(&["rm", "-q", file])?;
            } else {
                std::fs::write(repo.join(file), "x\n")?;
                git(&["add", file])?;
            }
            git(&["commit", "-q", "-m", id])?;
            let head = git(&["rev-parse", "HEAD"])?;
            merges.push(((id.to_owned(), head, String::new()), Vec::new()));
        }
        if spoil_last {
            merges[2].0.1 = "no-such-commit".to_owned();
        }
        let plan = parse_plan(&format!(
            "wave = 1\n{}{}{}",
            unit("U-1", first_check),
            unit("U-2", "true"),
            unit("U-3", "true")
        ))
        .map_err(|e| format!("{e:?}"))?;
        let project = parse_project(PROJECT)?;
        let thread = spawn_bisect(
            repo,
            temp.join("clone"),
            &merges,
            &project,
            &plan,
            &[],
            &Limiter::default(),
            Default::default(),
            None,
        );
        let result = thread.join().map_err(|_| "the thread panicked")?;
        drop(std::fs::remove_dir_all(&temp));
        Ok(result)
    }

    type Outcome2 = Result<Result<Guilty, BisectError>, Box<dyn std::error::Error>>;

    #[test]
    fn the_merge_that_removes_a_needed_file_is_found() -> Outcome {
        let guilty = bisect("test -f a.txt", false)?.map_err(|e| format!("{e:?}"))?;
        assert_eq!((guilty.unit.as_str(), guilty.index), ("U-2", 1));
        Ok(())
    }

    #[test]
    fn a_green_repeat_is_not_reproducible() -> Outcome {
        assert_eq!(bisect("true", false)?, Err(BisectError::NotReproducible));
        Ok(())
    }

    #[test]
    fn a_run_without_result_is_inconclusive() -> Outcome {
        assert_eq!(bisect("true", true)?, Err(BisectError::Inconclusive));
        Ok(())
    }
}
