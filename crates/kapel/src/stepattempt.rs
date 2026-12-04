//! One attempt on a template step, after the program has committed the project folder (R-109, R-110, R-023).

#![allow(dead_code, reason = "the running core calls this in a later unit")]

use std::path::Path;

use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::projectseed::seed_files;
use kapel_project::template::Step;

use crate::projectfiles::read_local;
use crate::remoteclone::core_git;
use crate::seedfolder::AS_KAPEL;
use crate::wire_steps::{StepEnv, record_step, waits_for_word};

/// The work tree without the files that likely hold secrets.
const NO_SECRETS: [&str; 5] = [
    ".",
    ":(exclude,glob)**/.env",
    ":(exclude,glob)**/.env.*",
    ":(exclude,glob)**/*.pem",
    ":(exclude,glob)**/*.key",
];

/// Commits the changes of the work tree as Kapel, likely secret files left out; nothing to commit is fine.
pub(crate) fn commit_folder(repo: &Path) -> Result<(), String> {
    core_git(repo, &[&["add", "-A", "--"][..], &NO_SECRETS].concat())?;
    if core_git(repo, &["diff", "--cached", "--name-only"])?.is_empty() {
        return Ok(());
    }
    let commit = [&AS_KAPEL[..], &["commit", "-q", "-m", "Kapel step files"]].concat();
    core_git(repo, &commit).map(drop)
}

/// What one attempt on a template step gave.
#[derive(Debug)]
#[allow(clippy::large_enum_variant, reason = "one value per attempt, taken apart at once")]
pub(crate) enum Attempt {
    /// The step passed; the caller appends the event.
    Done(Event),
    /// The evidence of the step is not written yet.
    NotWritten,
    /// Only the owner's word is missing.
    WaitsWord,
    Refused(String),
}

fn program() -> Who {
    Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    }
}

/// Commits the project folder and tries to pass `step` on its files.
pub(crate) fn attempt(project_dir: &Path, events: &[Recorded], step: Step, env: &StepEnv) -> Attempt {
    if let Err(error) = commit_folder(project_dir) {
        return Attempt::Refused(error);
    }
    if cfg!(windows) && step == Step::Skeleton {
        return Attempt::Refused("the skeleton step needs the sandbox: not on Windows".into());
    }
    if !written(project_dir, step) {
        return Attempt::NotWritten;
    }
    match record_step(project_dir, events, program(), step, env) {
        Ok(event) => Attempt::Done(event),
        Err(_) if waits_for_word(project_dir, events, step).is_some() => Attempt::WaitsWord,
        Err(error) => Attempt::Refused(error),
    }
}

/// Whether the evidence of `step` is there to be checked; an untouched seeded file is not evidence.
fn written(project_dir: &Path, step: Step) -> bool {
    let name = match step {
        Step::Description => "description",
        Step::Principles => "principles",
        Step::ViewConfirmation => "retelling",
        Step::Stack => "stack",
        Step::Structure => "structure",
        Step::Skeleton => "skeleton",
        Step::BaseVersion => return true,
        Step::Requirements | Step::Plan => return !still_seeded(project_dir, step),
    };
    project_dir.join(format!(".kapel/template/{name}.toml")).exists()
}

/// Whether the requirements or plan file of the project has exactly the text a new project is given.
fn still_seeded(project_dir: &Path, step: Step) -> bool {
    // A project that cannot be read is left to the step itself, which says why.
    let Ok((repo, file)) = read_local(project_dir) else {
        return false;
    };
    let (seeded_at, path) = match step {
        Step::Requirements => ("docs/requirements.md", file.requirements),
        _ => ("plan/plan.toml", file.plan),
    };
    let text = std::fs::read_to_string(repo.join(path)).ok();
    seed_files("", "", "")
        .into_iter()
        .any(|(at, seeded)| at == seeded_at && text.as_ref() == Some(&seeded))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_steps::tests::Dir;
    use kapel_journal::{Journal, read_all};
    use kapel_project::steplog::step_event;
    use kapel_runs::local::Limiter;
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A temp project repository.
    fn project(tag: &str) -> Result<Dir, Box<dyn std::error::Error>> {
        let dir = Dir::new(tag)?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        Ok(dir)
    }

    #[test]
    fn attempts_follow_what_is_written_and_what_the_owner_said() -> Outcome {
        let dir = project("attempt-steps")?;
        let path = dir.0.join("journal.jsonl");
        let env = StepEnv {
            claude: "claude".into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(10),
        };
        let tried = |step| read_all(&path).map(|read| attempt(&dir.0, &read.events, step, &env));
        let file = dir.0.join(".kapel/template/description.toml");
        let text = std::fs::read_to_string(&file)?;
        std::fs::remove_file(&file)?;
        let result = tried(Step::Description)?;
        assert!(matches!(result, Attempt::NotWritten), "{result:?}");
        std::fs::write(&file, text)?;
        let result = tried(Step::Description)?;
        let Attempt::Done(done) = result else {
            return Err(format!("{result:?}").into());
        };
        let mut journal = Journal::open(&path)?;
        journal.append(done)?;
        journal.append(step_event("demo", Step::Principles, program()))?;
        for (at, seeded) in seed_files("demo", "main", "linux") {
            if at == "docs/requirements.md" {
                std::fs::write(dir.0.join("requirements.md"), seeded)?;
            }
        }
        let result = tried(Step::Requirements)?;
        assert!(matches!(result, Attempt::NotWritten), "{result:?}");
        journal.append(step_event("demo", Step::Requirements, program()))?;
        let result = tried(Step::ViewConfirmation)?;
        assert!(matches!(result, Attempt::WaitsWord), "{result:?}");
        Ok(())
    }

    #[test]
    fn commit_folder_leaves_only_the_secret_files_uncommitted() -> Outcome {
        let dir = project("attempt-commit")?;
        std::fs::write(dir.0.join(".env"), "x")?;
        std::fs::write(dir.0.join(".kapel/server.key"), "x")?;
        // The second call has nothing to commit but the secret files.
        commit_folder(&dir.0)?;
        commit_folder(&dir.0)?;
        let left = core_git(&dir.0, &["status", "--porcelain", "-uall"])?;
        assert_eq!(String::from_utf8(left)?, "?? .env\n?? .kapel/server.key\n");
        assert_eq!(core_git(&dir.0, &["rev-list", "--count", "HEAD"])?, b"1\n");
        Ok(())
    }
}
