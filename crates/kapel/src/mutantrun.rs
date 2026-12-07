//! The mutants of a commit run in a clone, their judgments kept by fingerprint (R-056, R-055).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use kapel_code::judgments::{Judgment, fingerprint};
use kapel_code::mutants::{Candidate, LineRef};
use kapel_project::fastchecks::Mutants;
use kapel_wire::unitclone::create_unit_folder;

use crate::mutantlist::{ListAsk, exit_of, sandbox, selected};
use crate::mutantpick::MutantPick;
use crate::mutantstore::{load, save};

/// The mutants to run: those of `commit` since `base`.
#[derive(Debug, Clone)]
pub struct MutantAsk {
    pub list: ListAsk,
    pub repo: PathBuf,
    /// The clone is made here; the folder must not exist.
    pub folder: PathBuf,
    pub base: String,
    /// The tip the planned mutants are kept under.
    pub commit: String,
    pub commands: Mutants,
    /// The judgment store file.
    pub store: PathBuf,
    /// The setting that decides whether the unit gets mutants.
    pub pick: MutantPick,
}

/// What a run of the mutants answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutantRun {
    /// The mutants this start created.
    pub created: usize,
    /// The lines and mutation texts of the selected mutants that survived, now or at an earlier start.
    pub survivors: Vec<(LineRef, String)>,
}

/// The text of the finding of a surviving mutant: the first line of its mutation.
pub fn survived_text(change: &str) -> String {
    format!("mutant survived: {}", change.lines().next().unwrap_or_default().trim())
}

/// The output line of a surviving mutant in the form of a check's finding, which the gate parses.
pub fn finding_line(at: &LineRef, change: &str) -> String {
    format!("finding: {}:{} | {}", at.path, at.line, survived_text(change))
}

/// The exit of a gate step: a survivor is red, and a run that failed has none (no result).
pub fn gate_exit(run: &Result<MutantRun, String>) -> Option<i32> {
    let run = run.as_ref().ok()?;
    Some(i32::from(!run.survivors.is_empty()))
}

/// Runs the mutants not judged yet in a fresh clone of the commit, and removes the clone.
pub fn run_mutants(ask: &MutantAsk) -> Result<MutantRun, String> {
    create_unit_folder(&ask.repo, &ask.folder, "mutants", &ask.commit).map_err(|error| error.to_string())?;
    let run = run_in_clone(ask, &AtomicBool::new(false));
    // A failed removal must not change the answer.
    drop(fs::remove_dir_all(&ask.folder));
    run
}

/// [`run_mutants`] in the clone `ask.folder`, which has the commit checked out and is left in place.
/// Setting `cancel` stops before the next mutant.
pub fn run_in_clone(ask: &MutantAsk, cancel: &AtomicBool) -> Result<MutantRun, String> {
    let found = selected(&ask.list, &ask.folder, &ask.base, &ask.commit, &ask.commands)?;
    let found: Vec<(Candidate, String)> = found.into_iter().map(|one| (one.mutant, one.text)).collect();
    let mut store = load(&ask.store)?;
    // A mark without a judgment is left by a stopped run: its mutant is created again.
    store.abandon(&ask.commit);
    let created = store.plan(&ask.commit, &found);
    for (mutant, text) in found.iter().filter(|(mutant, _)| created.contains(mutant)) {
        if cancel.load(Ordering::Relaxed) {
            return Err("the mutants were stopped".to_owned());
        }
        let judgment = judge(ask, mutant)?;
        store.record(fingerprint(mutant, text), judgment);
        save(&ask.store, &store)?;
    }
    let survived =
        |(mutant, text): &&(Candidate, String)| store.judgment(&fingerprint(mutant, text)) == Some(Judgment::Survived);
    let survivors = found.iter().filter(survived);
    Ok(MutantRun {
        created: created.len(),
        survivors: survivors
            .map(|(mutant, _)| (mutant.at.clone(), mutant.change.clone()))
            .collect(),
    })
}

/// Runs the run command on one mutant; a non-zero exit means killed.
fn judge(ask: &MutantAsk, mutant: &Candidate) -> Result<Judgment, String> {
    let mut sandbox = sandbox(&ask.list);
    let vars = [
        ("KAPEL_MUTANT_PATH", mutant.at.path.clone()),
        ("KAPEL_MUTANT_LINE", mutant.at.line.to_string()),
        ("KAPEL_MUTANT_CHANGE", mutant.change.clone()),
    ];
    let vars = vars.map(|(name, value)| (name.to_owned(), value));
    sandbox.vars.extend(vars);
    let exit = exit_of(&ask.list, &ask.folder, ask.commands.run.clone(), &sandbox)?;
    Ok(if exit == 0 {
        Judgment::Survived
    } else {
        Judgment::Killed
    })
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::testdir::TestDir;
    use kapel_runs::local::Limiter;

    /// A repository whose tip adds lines 1 and 2 of the file `x`, both covered, with a mutant each.
    fn ask(dir: &TestDir) -> Result<MutantAsk, String> {
        let repo = dir.join("repo");
        fs::create_dir(&repo).map_err(|error| error.to_string())?;
        core_git(&repo, &["init", "-q"])?;
        let commit = |text: &str| -> Result<String, String> {
            fs::write(repo.join("x"), text).map_err(|error| error.to_string())?;
            let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            let unsigned = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "c"];
            core_git(&repo, &["add", "x"])?;
            core_git(&repo, &[&identity[..], &unsigned].concat())?;
            let tip = core_git(&repo, &["rev-parse", "HEAD"])?;
            Ok(String::from_utf8_lossy(&tip).trim().to_owned())
        };
        let (base, tip) = (commit("")?, commit("one\ntwo\n")?);
        Ok(MutantAsk {
            list: ListAsk {
                project: "demo".to_owned(),
                limiter: Limiter::default(),
                timeout: 30,
            },
            folder: dir.join("clone"),
            base,
            commit: tip,
            commands: Mutants {
                coverage: "printf 'x:%s\\n' 1 2".to_owned(),
                candidates: "printf 'x:%s:c\\n' 1 2".to_owned(),
                run: String::new(),
                timeout: 30,
            },
            store: dir.join("judgments.json"),
            pick: Default::default(),
            repo,
        })
    }

    fn answer(created: usize, lines: &[u32]) -> Result<MutantRun, String> {
        let at = |&line| {
            let at = LineRef {
                path: "x".to_owned(),
                line,
            };
            (at, "c".to_owned())
        };
        let survivors = lines.iter().map(at).collect();
        Ok(MutantRun { created, survivors })
    }

    #[test]
    fn a_second_start_on_the_same_tip_creates_no_mutant_and_keeps_the_answer() -> Result<(), String> {
        let dir = TestDir::new("kapel-mutantrun", "second").map_err(|error| error.to_string())?;
        let mut ask = ask(&dir)?;
        // Only the mutant of line 2 survives, and only with all three variables.
        ask.commands.run = "test $KAPEL_MUTANT_PATH:$KAPEL_MUTANT_LINE:$KAPEL_MUTANT_CHANGE = x:2:c".to_owned();
        let first = run_mutants(&ask);
        assert_eq!(first, answer(2, &[2]));
        assert_eq!(gate_exit(&first), Some(1));
        assert!(!ask.folder.exists());
        ask.commands.run = "no-such-command".to_owned();
        assert_eq!(run_mutants(&ask), answer(0, &[2]));
        Ok(())
    }

    #[test]
    fn a_command_that_does_not_run_gives_no_result_and_keeps_the_earlier_judgments() -> Result<(), String> {
        let dir = TestDir::new("kapel-mutantrun", "stopped").map_err(|error| error.to_string())?;
        let mut ask = ask(&dir)?;
        ask.commands.run = "if [ $KAPEL_MUTANT_LINE = 2 ]; then no-such-command; fi".to_owned();
        let stopped = run_mutants(&ask);
        let told = stopped.as_ref().is_err_and(|error| error.contains("did not run"));
        assert!(told, "{stopped:?}");
        assert_eq!(gate_exit(&stopped), None);
        assert!(!ask.folder.exists());
        // Line 1 keeps its judgment as survived; only line 2 is created again, and is killed.
        ask.commands.run = "false".to_owned();
        let next = run_mutants(&ask);
        assert_eq!(next, answer(1, &[1]));
        Ok(())
    }

    #[test]
    fn a_busy_limiter_gives_the_busy_error_and_no_result() -> Result<(), String> {
        let dir = TestDir::new("kapel-mutantrun", "busy").map_err(|error| error.to_string())?;
        let mut ask = ask(&dir)?;
        ask.list.limiter = Limiter {
            prefix: ["sh", "-c", "exit 78", "limiter"].map(str::to_owned).to_vec(),
            busy_code: 78,
            ..Limiter::default()
        };
        let busy = run_mutants(&ask);
        assert_eq!(busy, Err(crate::mutantlist::BUSY.to_owned()));
        assert_eq!(gate_exit(&busy), None);
        Ok(())
    }

    #[test]
    fn a_survivor_is_a_finding_line_with_file_line_and_mutation() {
        let at = LineRef {
            path: "src/a.rs".to_owned(),
            line: 7,
        };
        assert_eq!(
            finding_line(&at, "a + b -> a - b\nmore"),
            "finding: src/a.rs:7 | mutant survived: a + b -> a - b"
        );
    }

    #[test]
    fn a_run_without_survivors_is_green() {
        assert_eq!(gate_exit(&answer(2, &[])), Some(0));
    }
}
