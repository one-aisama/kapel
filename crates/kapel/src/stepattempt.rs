//! One attempt on a template step, after the program has committed the project folder (R-109, R-110, R-023).

use std::path::Path;

use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_project::projectseed::seed_files;
use kapel_project::template::Step;
use kapel_sessions::NewEvent;

use crate::existingcommit::{LeftOut, commit_only, kapel_files};
use crate::projectfiles::read_local;
use crate::remoteclone::core_git;
use crate::seedfolder::AS_KAPEL;
use crate::skeletonignore::add_ignore_lines;
use crate::skeletonrun::LIMITER_BUSY;
use crate::wire_basereview::REVIEWER_FAILED;
use crate::wire_steps::{REVIEW_FAILED, StepEnv, record_step_journaled, waits_for_word};

/// The globs of the files that likely hold secrets.
const SECRET_GLOBS: [&str; 13] = [
    "**/.env",
    "**/.env.*",
    "**/*.pem",
    "**/*.key",
    "**/id_rsa*",
    "**/id_ed25519*",
    "**/id_ecdsa*",
    "**/*.p12",
    "**/*.pfx",
    "**/*.kdbx",
    "**/credentials.json",
    "**/.netrc",
    "**/.npmrc",
];

/// The pathspec that keeps the unit folders out of the program's commits, whatever the ignore files say.
pub(crate) const UNITS_EXCLUDE: &str = ":(exclude).kapel/units";

/// Commits the changes of the work tree as Kapel, likely secret files left out and unstaged; nothing to commit is fine.
/// An existing project gets only its Kapel files committed and is given the paths left out (R-111).
pub(crate) fn commit_folder(repo: &Path, events: &[Recorded]) -> Result<LeftOut, String> {
    let secrets = |magic: &str| SECRET_GLOBS.map(|glob| format!(":({magic}glob){glob}"));
    // What the owner staged earlier stays on disk but is not committed by the program.
    core_git(
        repo,
        &[
            &["reset", "-q", "--"][..],
            &secrets("").iter().map(String::as_str).collect::<Vec<_>>(),
        ]
        .concat(),
    )?;
    let excluded = secrets("exclude,");
    if let Some(kept) = kapel_files(repo, events)? {
        return commit_only(repo, &kept, &excluded);
    }
    core_git(
        repo,
        &[
            &["add", "-A", "--", "."][..],
            &excluded.iter().map(String::as_str).collect::<Vec<_>>(),
        ]
        .concat(),
    )?;
    // `add` refuses an exclude of an ignored folder, so the unit folders are unstaged after it.
    core_git(repo, &["reset", "-q", "--", ".kapel/units"])?;
    if core_git(repo, &["diff", "--cached", "--name-only"])?.is_empty() {
        return Ok(LeftOut::new());
    }
    let commit = [&AS_KAPEL[..], &["commit", "-q", "-m", "Kapel step files"]].concat();
    core_git(repo, &commit).map(|_| LeftOut::new())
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
    /// The reviewer gave no verdict or the run limiter was busy: the step may be tried again.
    Retry(String),
    /// The Base version review did not pass; the reasons.
    ReviewFailed(String),
    Refused(String),
    /// A review session ran or known red was found: the journal events for the keeper to record, and what the attempt gave.
    Reviewed(Vec<NewEvent>, Box<Attempt>),
    /// The runs missed tools: their names for the keeper to record, and what the attempt gave (maybe `Reviewed`).
    Missing(Vec<String>, Box<Attempt>),
    /// The commit of an existing project left paths out: them, and what the attempt gave (maybe wrapped).
    LeftOut(LeftOut, Box<Attempt>),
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
    if step == Step::Skeleton
        && let Err(error) = add_ignore_lines(project_dir)
    {
        return Attempt::Refused(error);
    }
    let left = match commit_folder(project_dir, events) {
        Ok(left) => left,
        Err(error) => return Attempt::Refused(error),
    };
    let given = committed(project_dir, events, step, env);
    if left.is_empty() {
        given
    } else {
        Attempt::LeftOut(left, Box::new(given))
    }
}

/// Tries to pass `step` on the committed files.
fn committed(project_dir: &Path, events: &[Recorded], step: Step, env: &StepEnv) -> Attempt {
    if cfg!(windows) && step == Step::Skeleton {
        return Attempt::Refused("the skeleton step needs the sandbox: not on Windows".into());
    }
    if !written(project_dir, step) {
        return Attempt::NotWritten;
    }
    let (mut journal, mut missing) = (Vec::new(), Vec::new());
    let to = (&mut journal, &mut missing);
    let result = record_step_journaled(project_dir, events, program(), step, env, to);
    let given = match result {
        Ok(event) => Attempt::Done(event),
        Err(_) if waits_for_word(project_dir, events, step).is_some() => Attempt::WaitsWord,
        Err(error) if error.starts_with(REVIEW_FAILED) => Attempt::ReviewFailed(error),
        Err(error) if error.contains(REVIEWER_FAILED) => Attempt::Retry(error),
        Err(error) if error.lines().any(|line| line.ends_with(LIMITER_BUSY)) => Attempt::Retry(error),
        Err(error) => Attempt::Refused(error),
    };
    let given = if journal.is_empty() {
        given
    } else {
        Attempt::Reviewed(journal, Box::new(given))
    };
    // A Skeleton step may miss a tool and still pass with events for the journal.
    if missing.is_empty() {
        given
    } else {
        Attempt::Missing(missing, Box::new(given))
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
    fn unit_folders_stay_out_of_the_commit_whatever_gitignore_says() -> Outcome {
        let dir = project("unit-folders-out")?;
        let nested = dir.0.join(".kapel/units/U-002");
        std::fs::create_dir_all(&nested)?;
        core_git(&nested, &["init", "-q", "-b", "main"])?;
        let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
        core_git(
            &nested,
            &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat(),
        )?;
        std::fs::create_dir_all(dir.0.join(".kapel/units/U-001"))?;
        std::fs::write(dir.0.join(".kapel/units/U-001/x"), "x")?;
        std::fs::write(dir.0.join(".kapel/units/U-001.base"), "base")?;
        std::fs::write(dir.0.join("other.rs"), "fn main() {}")?;
        std::fs::write(dir.0.join(".gitignore"), "target/\n")?;
        std::fs::write(dir.0.join(".git/info/exclude"), "")?;
        core_git(&dir.0, &["add", "-f", ".kapel/units/U-001/x"])?;
        commit_folder(&dir.0, &[])?;
        let files = String::from_utf8(core_git(&dir.0, &["ls-tree", "-r", "--name-only", "HEAD"])?)?;
        assert!(files.contains("other.rs\n") && !files.contains("units"), "{files}");
        Ok(())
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reviewer_without_a_verdict_is_retried_and_a_failed_review_is_refused() -> Outcome {
        for (answer, retry) in [("maybe", true), ("VERDICT: fail", false)] {
            let dir = project(&format!("attempt-review-{retry}"))?;
            let path = dir.0.join("journal.jsonl");
            let mut journal = Journal::open(&path)?;
            for step in Step::all().into_iter().take_while(|step| *step != Step::BaseVersion) {
                journal.append(step_event("demo", step, program()))?;
            }
            let script = format!(
                "#!/bin/sh\nwhile read -r line; do\n    case \"$line\" in *'\"type\":\"user\"'*) ;; *) continue ;; esac\n    \
                 printf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m\",\"capabilities\":[]}}'\n    \
                 printf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"s\",\"result\":\"{answer}\"}}'\ndone\n"
            );
            let claude = dir.0.join("claude.sh");
            crate::testdir::write_exec(&claude, &script)?;
            let env = StepEnv {
                claude: claude.to_string_lossy().into_owned(),
                limiter: Limiter::default(),
                review_timeout: Duration::from_secs(10),
            };
            let Attempt::Reviewed(_, result) = attempt(&dir.0, &read_all(&path)?.events, Step::BaseVersion, &env)
            else {
                return Err("the review session is not carried".into());
            };
            assert_eq!(matches!(*result, Attempt::Retry(_)), retry, "{answer}: {result:?}");
            assert_eq!(
                matches!(*result, Attempt::ReviewFailed(_)),
                !retry,
                "{answer}: {result:?}"
            );
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_skeleton_step_refused_by_a_busy_limiter_is_retried() -> Outcome {
        let dir = project("attempt-busy")?;
        let skeleton = "build = \"true\"\nlinter = \"true\"\ntests = \"true\"\n";
        std::fs::write(dir.0.join(".kapel/template/skeleton.toml"), skeleton)?;
        let env = StepEnv {
            claude: "claude".into(),
            limiter: Limiter {
                prefix: ["sh", "-c", "exit 78"].map(str::to_owned).to_vec(),
                ..Limiter::default()
            },
            review_timeout: Duration::from_secs(10),
        };
        let result = attempt(&dir.0, &[], Step::Skeleton, &env);
        assert!(matches!(result, Attempt::Retry(_)), "{result:?}");
        Ok(())
    }

    #[test]
    fn commit_folder_leaves_only_the_secret_files_uncommitted() -> Outcome {
        let dir = project("attempt-commit")?;
        std::fs::write(dir.0.join(".env"), "x")?;
        std::fs::write(dir.0.join(".kapel/server.key"), "x")?;
        // The second call has nothing to commit but the secret files.
        commit_folder(&dir.0, &[])?;
        commit_folder(&dir.0, &[])?;
        let left = core_git(&dir.0, &["status", "--porcelain", "-uall"])?;
        assert_eq!(String::from_utf8(left)?, "?? .env\n?? .kapel/server.key\n");
        assert_eq!(core_git(&dir.0, &["rev-list", "--count", "HEAD"])?, b"1\n");
        Ok(())
    }

    #[test]
    fn commit_folder_unstages_what_the_owner_staged_of_the_secrets() -> Outcome {
        let dir = project("attempt-unstage")?;
        for name in ["id_rsa", ".env", "notes.txt"] {
            std::fs::write(dir.0.join(name), "x")?;
        }
        core_git(&dir.0, &["add", "-f", "id_rsa", ".env"])?;
        commit_folder(&dir.0, &[])?;
        let left = core_git(&dir.0, &["status", "--porcelain", "-uall"])?;
        assert_eq!(String::from_utf8(left)?, "?? .env\n?? id_rsa\n");
        assert!(dir.0.join("id_rsa").is_file() && dir.0.join(".env").is_file());
        let tracked = core_git(&dir.0, &["ls-files"])?;
        assert!(String::from_utf8(tracked)?.contains("notes.txt"));
        Ok(())
    }
}
