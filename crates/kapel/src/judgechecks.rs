//! Judges the steps of a unit gate by what the project already had (R-112).

use std::path::Path;

use kapel_gate::knownfindings::{Judgement, KnownFindings};
use kapel_gate::knownred::KnownRed;
use kapel_gate::lintscope::only_old_files;
use kapel_gate::place::{Finding, Place};
use kapel_runs::local::GateRun;

/// Whether the red step `step` of the check `id` is green by its `output`, and the note that says
/// so or names the new findings, with the check the note is told under; `None` when the output cannot be judged, so the step stays red.
pub(crate) fn judge(known: &KnownFindings, step: &str, id: &str, output: &str) -> Option<(bool, &'static str, String)> {
    let Judgement::New(new) = known.new_in(id, output) else {
        return None;
    };
    if new.is_empty() {
        return Some((true, "known red", format!("step {step}: only known findings")));
    }
    let new: Vec<String> = new.iter().map(line_of).collect();
    let note = format!("step {step}: new findings: {}", new.join(", "));
    Some((false, "known red", note))
}

/// Green with a note when the red linter `output` names only tracked files the unit does not change;
/// `None`, so the step stays red, otherwise and when the changed files cannot be told.
pub(crate) fn judge_lint(
    step: &str,
    output: &str,
    tracked: &[String],
    changed: Option<&[String]>,
) -> Option<(bool, &'static str, String)> {
    let note = format!("step {step}: only files the unit does not change");
    only_old_files(output, tracked, changed?).then_some((true, "known red", note))
}

/// Whether the step `step` that names the `failing` tests is green: all of them are quarantined or
/// known red. With it the check the note is told under, and the note.
pub(crate) fn judge_tests(
    (quarantined, known): (&[String], Option<&KnownRed>),
    (step, passed): (&str, bool),
    failing: &[String],
) -> (bool, &'static str, String) {
    let mut new = known.map_or_else(|| failing.to_vec(), |list| list.new_failures(failing));
    new.retain(|name| !quarantined.contains(name));
    let (what, names) = match (new.is_empty(), passed) {
        (true, _) => ("only quarantined or known failures", failing),
        (false, true) => ("exit 0, red: new failing test", new.as_slice()),
        (false, false) => ("new failures", new.as_slice()),
    };
    let excused = new.is_empty() && failing.iter().any(|name| quarantined.contains(name));
    // Without a known red list the judgment is the quarantine's alone.
    let check = if excused || known.is_none() {
        "quarantine"
    } else {
        "known red"
    };
    let note = format!("step {step}: {what}: {}", names.join(", "));
    (new.is_empty(), check, note)
}

/// Makes the step `at` of `run` red. The steps after it do not count, nor does what went wrong in them;
/// their outputs kept in the clone `folder` are removed, so they are told as never run.
pub(crate) fn fail_at(run: &mut GateRun, folder: &Path, at: usize) {
    for (index, step) in run.gate.steps.iter_mut().enumerate().skip(at) {
        step.exit = (index == at).then_some(1);
        if index > at {
            // A step that left no output has nothing to remove.
            drop(std::fs::remove_file(
                folder.join(".git").join(format!("kapel-step-output-{index}")),
            ));
        }
    }
    run.crashed.clear();
    run.unstarted.clear();
    run.limiter_busy = false;
}

/// Whether the last line of `tail` is the note of a step that exited 0 and was turned red (R-112).
pub(crate) fn red_under_exit_0(tail: &str) -> bool {
    let line = tail.lines().rev().find(|line| !line.trim().is_empty());
    line.is_some_and(|line| line.contains(": exit 0, red: new failing test: "))
}

/// Adds the line `text` to the kept output at `path`; a step that left none gets one.
pub(crate) fn add_line(path: &Path, text: &str) {
    use std::io::Write;
    let file = std::fs::OpenOptions::new().append(true).create(true).open(path);
    // Without the line the end is told by the output alone.
    drop(file.and_then(|mut file| writeln!(file, "\n{text}")));
}

fn line_of(finding: &Finding) -> String {
    let text = &finding.text;
    match &finding.place {
        Place::Line { file, line } => format!("{file}:{line} {text}"),
        Place::File(name) | Place::Package(name) => format!("{name} {text}"),
        Place::Unknown => text.clone(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::process::Command;
    use std::sync::Arc;

    use kapel_gate::knownfindings::KnownFindings;
    use kapel_project::card::ProjectKind;
    use kapel_runs::local::{Limiter, Step};

    use crate::findingsjournal::Told;
    use crate::gatejob::{SYSTEM_CHECK, quarantined, spawn_gate_telling};

    #[test]
    fn only_new_findings_and_lint_of_changed_files_are_red() -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::testdir::TestDir::new("judgechecks", "gate")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        let git = |args: &[&str]| {
            let mut command = Command::new("git");
            command.arg("-C").arg(&repo);
            command.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
            command.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
            command.args(args).output()
        };
        git(&["init", "-q"])?;
        std::fs::write(repo.join("a.py"), "a\n")?;
        git(&["add", "-A"])?;
        git(&["commit", "-q", "-m", "a"])?;
        let base = String::from_utf8(git(&["rev-parse", "HEAD"])?.stdout)?;
        std::fs::write(repo.join("b.py"), "b\n")?;
        git(&["add", "-A"])?;
        git(&["commit", "-q", "-m", "b"])?;
        std::fs::create_dir_all(dir.join("units"))?;
        let commit = String::from_utf8(git(&["rev-parse", "HEAD"])?.stdout)?
            .trim()
            .to_owned();
        let owner = kapel_journal::Who {
            role: kapel_model::Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let mut core = kapel_core::core::Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let registered =
            crate::wire_register::register_event(core.events_after(0), "demo", ProjectKind::Existing, owner)?;
        core.record(registered.ok_or("registered twice")?.1)?;
        let old = [("scan", "finding: a.py:3 | B101 assert used\n")];
        let known = KnownFindings::from_outputs(old);
        kapel_wire::knownredlog::record_known_findings(&mut core, "demo", &commit, &known)?;
        let name = format!("{SYSTEM_CHECK}scan");
        let (green, red) = ([Some(0), Some(0)], [Some(1), None]);
        let known_note = format!("step {name}: only known findings");
        let new_note = format!("step {name}: new findings: b.py:1 B102 other");
        let lint_note = "step lint: only files the unit does not change".to_owned();
        for (check, found, based, exits, note) in [
            (&*name, "finding: a.py:40 | B101 moved", true, green, Some(known_note)),
            (&*name, "finding: b.py:1 | B102 other", true, red, Some(new_note)),
            ("lint", "a.py:1: unused", true, green, Some(lint_note)),
            ("lint", "b.py:1: unused", true, red, None),
            ("lint", "a.py:1: unused", false, red, None),
        ] {
            let file = dir.join("units").join("U-1.base");
            if based {
                std::fs::write(file, &base)?;
            } else {
                std::fs::remove_file(file)?;
            }
            let step = |name: &str, run: String| Step {
                name: name.to_owned(),
                run,
                heavy: false,
                timeout_secs: 30,
            };
            let check = step(check, format!("echo '{found}'; exit 1"));
            let (to, from) = std::sync::mpsc::channel();
            let thread = spawn_gate_telling(
                repo.clone(),
                dir.join("units"),
                "U-1".to_owned(),
                commit.clone(),
                vec![check, step("after", "true".to_owned())],
                Limiter::default(),
                "demo".to_owned(),
                Arc::default(),
                None,
                Default::default(),
                Some(to),
                None,
                Default::default(),
                quarantined(core.events_after(0), "demo"),
            );
            let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
            let got: Vec<_> = gate.steps.iter().map(|one| one.exit).collect();
            assert_eq!(got, exits, "{found}");
            let notes: Vec<_> = from
                .try_iter()
                .filter_map(|told| match told {
                    Told::Findings(told) if told.check == "known red" => told.findings.into_iter().next(),
                    _ => None,
                })
                .map(|one| one.text)
                .collect();
            assert_eq!(notes, Vec::from_iter(note), "{found}");
        }
        Ok(())
    }
}
