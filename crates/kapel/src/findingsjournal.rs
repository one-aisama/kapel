//! The findings of a red system check of a handed-in unit, journaled with their place (R-145).

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use kapel_core::core::Core;
use kapel_gate::place::{Finding, Place, findings};
use kapel_gate::steps::{Gate, StepResult, outcome_of};
use kapel_gate::testoutcome::parse_outcomes;
use kapel_model::RunOutcome;
use kapel_runs::local::{Limiter, Step, Unstarted, run_gate_report};
use kapel_runs::sandbox::Sandbox;
use serde_json::{Value, json};

use kapel_wire::quarantinelog::{outcomes_data, replay};

use crate::feed::write;
use crate::gatejob::SYSTEM_CHECK;
use crate::gatenotice;
use crate::mutantlist::missing_tools_of;
use crate::quarantineact::quarantine_unstable;
use crate::recover::program_event;
use crate::stepoutput::{run_step, tail};

/// Where the step of a gate at `index` leaves its output: in the clone, outside its work tree;
/// on Windows as the command shell takes it.
fn output_of(windows: bool, index: usize) -> String {
    let slash = if windows { '\\' } else { '/' };
    format!(".git{slash}kapel-step-output-{index}")
}

/// Where the Windows read of the output leaves its copy.
const WINDOWS_COPY: &str = r".git\kapel-check-copy";

/// How much of the end of that copy is read.
const COPY_BYTES: u64 = 16 * 1024;

/// How much of the end of the output of a red step is journaled.
pub(crate) const ENDED_BYTES: u64 = 4 * 1024;

/// Stands for the output of a red step that cannot be read.
const UNREADABLE: &str = "the output of the step could not be read";

/// How much of the end of the output of a step is read for test outcomes.
const OUTCOME_BYTES: u64 = 256 * 1024;

/// How the journaled output of a step that did not start begins.
pub(crate) const NOT_STARTED: &str = "step did not start: ";

/// `steps` where each step sends both its streams to its own file of [`output_of`]; its exit code stays.
pub(crate) fn keeping_output(steps: Vec<Step>) -> Vec<Step> {
    keeping_output_on(cfg!(windows), steps)
}

fn keeping_output_on(windows: bool, mut steps: Vec<Step>) -> Vec<Step> {
    for (index, step) in steps.iter_mut().enumerate() {
        let output = output_of(windows, index);
        step.run = if windows {
            windows_keeping(&step.run, &output)
        } else {
            format!("exec > {output} 2>&1\n{}", step.run)
        };
    }
    steps
}

/// One line of `cmd.exe` that runs `script` in a `cmd.exe` of its own, with both streams kept.
/// Every character the outer shell would act on is escaped, so the inner one gets the script as
/// it is, and its exit code is that of the line. More lines than one stay more, so do not run.
fn windows_keeping(script: &str, output: &str) -> String {
    let mut escaped = String::new();
    for next in script.trim_end().chars() {
        if r#"()<>&|^""#.contains(next) {
            escaped.push('^');
        }
        escaped.push(next);
    }
    format!(r#"cmd.exe /d /s /c ^"{escaped}^" > {output} 2>&1"#)
}

/// The step that reads the output kept by the step at `index`; on Windows into [`WINDOWS_COPY`],
/// as a step there hands no output back.
fn read_step(windows: bool, index: usize) -> Step {
    let output = output_of(windows, index);
    let run = if windows {
        format!("type {output} > {WINDOWS_COPY}")
    } else {
        format!("cat {output}")
    };
    Step {
        name: "findings".to_owned(),
        run,
        heavy: false,
        timeout_secs: 30,
    }
}

/// The end of the output kept by the step at `index`, read by a step in `sandbox`; `None` if it cannot be had.
fn kept_output(folder: &Path, index: usize, limiter: &Limiter, sandbox: &Sandbox) -> Option<String> {
    if !cfg!(windows) {
        let ended = run_step(folder, read_step(false, index), limiter, sandbox);
        return (ended.exit == Some(0)).then(|| ended.output.unwrap_or_default());
    }
    let copy = folder.join(WINDOWS_COPY);
    // A file by this name, even a link, must not pass for the copy.
    if fs::remove_file(&copy).is_err() && copy.symlink_metadata().is_ok() {
        return None;
    }
    let run = run_gate_report(folder, &[read_step(true, index)], limiter, sandbox);
    // A link could lead out of the sandbox, so only a regular file is read.
    if run.gate.steps.first()?.exit != Some(0) || !copy.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut file = File::open(&copy).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(COPY_BYTES))).ok()?;
    let mut bytes = Vec::new();
    file.take(COPY_BYTES).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What a gate thread tells the journal.
pub(crate) enum Told {
    Findings(CheckFindings),
    /// A step that ended red or with no result, with the end of its output.
    Ended(StepEnd),
    /// The test outcome lines of the gate of a commit, with the commit as their input (R-150).
    Outcomes(TestOutcomes),
}

/// The outcomes of the tests in the gate of a commit.
pub(crate) struct TestOutcomes {
    unit: String,
    commit: String,
    results: Vec<(String, bool)>,
}

/// How a step of the gate of a commit ended, and the end of its output.
pub(crate) struct StepEnd {
    pub(crate) unit: String,
    pub(crate) commit: String,
    pub(crate) step: String,
    pub(crate) exit: Option<i32>,
    pub(crate) tail: String,
    pub(crate) missing_tool: bool,
}

/// What one red system check found in a commit of a unit.
pub(crate) struct CheckFindings {
    pub(crate) unit: String,
    pub(crate) commit: String,
    pub(crate) check: String,
    pub(crate) findings: Vec<Finding>,
}

/// Reads the end of the output that the red system check of `gate`, if there is one, left in the
/// gate's clone, and sends the findings in it. No check runs again.
pub(crate) fn tell(
    to: &Sender<Told>,
    (unit, commit): (&str, &str),
    folder: &Path,
    gate: &Gate,
    limiter: &Limiter,
    sandbox: &Sandbox,
) {
    let red = |step: &StepResult| outcome_of(step.exit) == RunOutcome::Red;
    let Some((index, check)) = (gate.steps.iter().enumerate()).find_map(|(index, step)| {
        Some(index)
            .zip(step.name.strip_prefix(SYSTEM_CHECK))
            .filter(|_| red(step))
    }) else {
        return;
    };
    // Read inside the sandbox, so a link left there leads nowhere outside; nothing to prepare.
    let mut sandbox = sandbox.clone();
    sandbox.prepare.clear();
    let Some(output) = kept_output(folder, index, limiter, &sandbox) else {
        eprintln!("kapel: no findings of the check {check:?}: its output cannot be had");
        return;
    };
    let findings = findings(&output);
    if findings.is_empty() {
        return;
    }
    let (unit, commit, check) = (unit.to_owned(), commit.to_owned(), check.to_owned());
    // A feed that is gone journals nothing any more.
    drop(to.send(Told::Findings(CheckFindings {
        unit,
        commit,
        check,
        findings,
    })));
}

/// Sends the end of the output of each step of `gate` that ended red or with no result, kept in the
/// clone `folder`; a step that did not start has the text of the limiter in place of the output, and
/// one whose kept output is no regular file that can be read has [`UNREADABLE`], unless the gate was
/// `cancelled` and the step has no result. A step with no result and no output after the first one
/// that is not green is taken as never run and not sent.
pub(crate) fn tell_ends(
    to: &Sender<Told>,
    (unit, commit): (&str, &str),
    folder: &Path,
    (gate, unstarted, missed_tools): (&Gate, &[Unstarted], &[String]),
    cancelled: bool,
) {
    let first = gate.steps.iter().position(|step| step.exit != Some(0));
    // A cancelled gate has no result of the step it stopped, whatever output that step left.
    let told = |step: &&StepResult| step.exit != Some(0) && !(cancelled && step.exit.is_none());
    for (index, step) in gate.steps.iter().enumerate().filter(|(_, step)| told(step)) {
        let missed = unstarted
            .iter()
            .find(|missed| step.exit.is_none() && missed.step == step.name);
        let tail = match missed {
            Some(missed) => format!("{NOT_STARTED}{}", missed.text),
            None => match tail(&folder.join(output_of(cfg!(windows), index)), ENDED_BYTES) {
                Ok(tail) => tail,
                // The gate stopped before this step: it is planned only.
                Err(_) if step.exit.is_none() && first != Some(index) => continue,
                Err(_) => UNREADABLE.to_owned(),
            },
        };
        // A step the judgment turned red under exit 0 is told with the exit it had.
        let exit = if step.exit == Some(1) && crate::judgechecks::red_under_exit_0(&tail) {
            Some(0)
        } else {
            step.exit
        };
        let why = missed.map(|missed| missed.text.as_str());
        let missing_tool = step.exit.is_none() && gatenotice::of_missing_tool(missed_tools, why);
        let (unit, commit, step) = (unit.to_owned(), commit.to_owned(), step.name.clone());
        // A feed that is gone journals nothing any more.
        drop(to.send(Told::Ended(StepEnd {
            unit,
            commit,
            step,
            exit,
            tail,
            missing_tool,
        })));
    }
}

/// Sends the reason a `step` ended with no result, as the output of the step with no exit.
pub(crate) fn tell_no_result(to: &Sender<Told>, (unit, commit): (&str, &str), step: &str, why: &str) {
    // A feed that is gone journals nothing any more.
    drop(to.send(Told::Ended(StepEnd {
        unit: unit.to_owned(),
        commit: commit.to_owned(),
        step: step.to_owned(),
        exit: None,
        tail: format!("no result: {why}\n"),
        missing_tool: !missing_tools_of(why).is_empty(),
    })));
}

/// Sends the test outcome lines in the kept output of all steps of `gate` in the clone `folder` as
/// one message; a gate with no outcome line sends nothing.
pub(crate) fn tell_outcomes(to: &Sender<Told>, (unit, commit): (&str, &str), folder: &Path, gate: &Gate) {
    let mut results = Vec::new();
    for index in 0..gate.steps.len() {
        if let Ok(text) = tail(&folder.join(output_of(cfg!(windows), index)), OUTCOME_BYTES) {
            results.extend(parse_outcomes(&text));
        }
    }
    if results.is_empty() {
        return;
    }
    let (unit, commit) = (unit.to_owned(), commit.to_owned());
    // A feed that is gone journals nothing any more.
    drop(to.send(Told::Outcomes(TestOutcomes { unit, commit, results })));
}

/// The findings the gate threads of one feed have sent and that wait for the journal.
pub(crate) struct FindingsJournal {
    sender: Sender<Told>,
    receiver: Receiver<Told>,
}

impl Default for FindingsJournal {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self { sender, receiver }
    }
}

impl FindingsJournal {
    pub(crate) fn sender(&self) -> Sender<Told> {
        self.sender.clone()
    }

    /// Journals an event check_findings for each red check and gate_step_output for each red step
    /// sent so far; the journal replaces secrets.
    pub(crate) fn record(&self, core: &mut Core, project: &str) {
        let mut tested = false;
        for told in self.receiver.try_iter() {
            let found = match told {
                Told::Findings(found) => found,
                Told::Outcomes(one) => {
                    let observed = replay(core.events_after(0), project).0;
                    let data = outcomes_data(&observed, &one.commit, &one.results);
                    let mut event = program_event(project, "test_outcomes", Some(&one.unit));
                    event.data = Some(data);
                    event.commit = Some(one.commit);
                    write(core, event);
                    tested = true;
                    continue;
                }
                Told::Ended(end) => {
                    record_end(core, project, end);
                    continue;
                }
            };
            let places: Vec<Value> = found.findings.iter().map(data_of).collect();
            let data = json!({"check": found.check, "findings": places});
            let mut event = program_event(project, "check_findings", Some(&found.unit));
            event.data = Some(data);
            event.commit = Some(found.commit);
            write(core, event);
        }
        if tested && let Err(error) = quarantine_unstable(core, project) {
            eprintln!("kapel: no quarantine of unstable tests: {error}");
        }
    }
}

/// Journals the end of a step; the journal replaces secrets in its output, and the owner is told of it unless it
/// waits for a missing tool, which has its own item.
pub(crate) fn record_end(core: &mut Core, project: &str, end: StepEnd) {
    let data = json!({"step": end.step, "exit": end.exit, "output": end.tail});
    let mut event = program_event(project, "gate_step_output", Some(&end.unit));
    event.data = Some(data);
    event.commit = Some(end.commit);
    match core.record(event) {
        Ok(recorded) => {
            let data = recorded.event().data.clone().unwrap_or_default();
            let output = data["output"].as_str().unwrap_or_default();
            if !end.missing_tool {
                gatenotice::tell(core, project, &end.unit, &end.step, end.exit, output);
            }
        }
        Err(error) => eprintln!("kapel: an event is not recorded: {error}"),
    }
}

fn data_of(finding: &Finding) -> Value {
    let text = &finding.text;
    match &finding.place {
        Place::Line { file, line } => json!({"file": file, "line": line, "text": text}),
        Place::File(file) => json!({"file": file, "text": text}),
        Place::Package(package) => json!({"package": package, "text": text}),
        Place::Unknown => json!({"text": text}),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use kapel_runs::local::run_gate_report;
    use kapel_wire::systemchecks::SystemCheck;

    use super::*;
    use crate::gatejob::with_system_checks;
    use crate::testdir::TestDir;

    #[test]
    fn a_red_check_gives_an_event_with_file_and_line() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "red")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let (limiter, sandbox) = (Limiter::default(), Sandbox::default());
        std::fs::create_dir(dir.join(".git"))?;
        // The first check prints its finding on its first run only: it must come from the red run.
        let once = "test -e ran && exit 1; touch ran; echo 'finding: src/a.rs:12 | long line'; exit 1";
        for script in [once, "echo plain; exit 1"] {
            let check = SystemCheck {
                id: "size".to_owned(),
                script: script.to_owned(),
            };
            let steps = keeping_output(with_system_checks(Vec::new(), "", Ok(vec![check]), 30));
            let gate = run_gate_report(&dir, &steps, &limiter, &sandbox).gate;
            let to = journal.sender();
            tell(&to, ("U-1", "abc"), &dir, &gate, &limiter, &sandbox);
        }
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let found: Vec<_> = events.filter(|event| event.kind == "check_findings").collect();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].unit.as_deref(), Some("U-1"));
        assert_eq!(found[0].commit.as_deref(), Some("abc"));
        let places = json!([{"file": "src/a.rs", "line": 12, "text": "long line"}]);
        assert_eq!(found[0].data, Some(json!({"check": "size", "findings": places})));
        Ok(())
    }

    #[test]
    fn a_red_step_and_a_step_without_result_journal_their_output_and_a_green_one_not()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "ends")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        let step = |name: &str, run: &str| Step {
            name: name.to_owned(),
            run: run.to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let long = "printf '%05000d' 0; echo end; exit 1";
        for steps in [
            vec![step("fmt", "echo fine"), step("test", long)],
            vec![step("unit check", "echo cut; kill -9 $$")],
            vec![step("fmt", "echo fine"), step("unit check", "echo fine")],
        ] {
            let gate = run_gate_report(&dir, &keeping_output(steps), &Limiter::default(), &Sandbox::default()).gate;
            tell_ends(&journal.sender(), ("U-1", "abc"), &dir, (&gate, &[], &[]), false);
        }
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let ended: Vec<_> = events.filter(|event| event.kind == "gate_step_output").collect();
        assert_eq!(ended.len(), 2);
        assert_eq!(ended[0].commit.as_deref(), Some("abc"));
        let first = ended[0].data.clone().unwrap_or_default();
        assert_eq!((&first["step"], &first["exit"]), (&json!("test"), &json!(1)));
        let text = first["output"].as_str().unwrap_or_default();
        assert_eq!(text.len(), 4096);
        assert!(text.ends_with("0end\n"));
        let second = ended[1].data.clone().unwrap_or_default();
        assert_eq!(second, json!({"step": "unit check", "exit": null, "output": "cut\n"}));
        Ok(())
    }

    #[test]
    fn a_cancelled_gate_tells_no_step_without_result_but_a_red_one() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "cancelled")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let step = |name: &str, exit| StepResult {
            name: name.to_owned(),
            exit,
        };
        std::fs::create_dir(dir.join(".git"))?;
        let unread = Gate {
            steps: vec![step("fmt", Some(0)), step("test", None)],
        };
        tell_ends(&journal.sender(), ("U-1", "abc"), &dir, (&unread, &[], &[]), true);
        tell_ends(&journal.sender(), ("U-3", "abc"), &dir, (&unread, &[], &[]), false);
        std::fs::write(dir.join(output_of(cfg!(windows), 0)), "boom\n")?;
        std::fs::write(dir.join(output_of(cfg!(windows), 1)), "half\n")?;
        let stopped = Gate {
            steps: vec![step("fmt", Some(1)), step("test", None)],
        };
        tell_ends(&journal.sender(), ("U-2", "abc"), &dir, (&stopped, &[], &[]), true);
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let ended: Vec<_> = events.filter(|event| event.kind == "gate_step_output").collect();
        assert_eq!(ended.len(), 2);
        let first = ended[0].data.clone().unwrap_or_default();
        assert_eq!((&first["step"], &first["output"]), (&json!("test"), &json!(UNREADABLE)));
        assert_eq!(
            ended[1].data,
            Some(json!({"step": "fmt", "exit": 1, "output": "boom\n"}))
        );
        Ok(())
    }

    #[test]
    fn a_step_that_did_not_start_journals_the_marker_and_the_limiter_text() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "unstarted")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let gate = Gate {
            steps: vec![StepResult {
                name: "test".to_owned(),
                exit: None,
            }],
        };
        let missed = Unstarted {
            step: "test".to_owned(),
            text: "limiter: no scope\n".to_owned(),
        };
        tell_ends(&journal.sender(), ("U-1", "abc"), &dir, (&gate, &[missed], &[]), false);
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let ended: Vec<_> = events.filter(|event| event.kind == "gate_step_output").collect();
        assert_eq!(ended.len(), 1);
        let output = "step did not start: limiter: no scope\n";
        assert_eq!(
            ended[0].data,
            Some(json!({"step": "test", "exit": null, "output": output}))
        );
        Ok(())
    }

    #[test]
    fn a_limiter_that_fails_before_the_step_gives_no_result_and_its_text() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "limiter-fails")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        std::fs::write(dir.join("fail.sh"), "echo 'limiter: no scope' >&2\nexit 1\n")?;
        let limiter = Limiter {
            prefix: vec!["bash".to_owned(), "fail.sh".to_owned()],
            ..Limiter::default()
        };
        let step = Step {
            name: "test".to_owned(),
            run: "echo hi".to_owned(),
            heavy: true,
            timeout_secs: 30,
        };
        let run = run_gate_report(&dir, &keeping_output(vec![step]), &limiter, &Sandbox::default());
        assert_eq!(run.gate.outcome(), RunOutcome::NoResult);
        tell_ends(
            &journal.sender(),
            ("U-1", "abc"),
            &dir,
            (&run.gate, &run.unstarted, &[]),
            false,
        );
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let ended: Vec<_> = events.filter(|event| event.kind == "gate_step_output").collect();
        assert_eq!(ended.len(), 1);
        let output = "step did not start: limiter: no scope\n";
        assert_eq!(
            ended[0].data,
            Some(json!({"step": "test", "exit": null, "output": output}))
        );
        Ok(())
    }

    #[test]
    fn a_step_with_no_result_journals_its_reason_with_exit_null() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "noresult")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        tell_no_result(&journal.sender(), ("U-1", "abc"), "mutants", "why not");
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let ended: Vec<_> = events.filter(|event| event.kind == "gate_step_output").collect();
        assert_eq!(ended.len(), 1);
        let data = json!({"step": "mutants", "exit": null, "output": "no result: why not\n"});
        assert_eq!(ended[0].data, Some(data));
        Ok(())
    }

    /// Runs a gate of 40 tests, t1 failing when `t1` is "fail", and tells its outcomes.
    fn run_forty(dir: &TestDir, journal: &FindingsJournal, t1: &str) -> Result<(), Box<dyn std::error::Error>> {
        let run =
            format!("for i in $(seq 2 40); do echo \"test-outcome: t$i | pass\"; done; echo 'test-outcome: t1 | {t1}'");
        let step = Step {
            name: "tests".to_owned(),
            run,
            heavy: false,
            timeout_secs: 30,
        };
        let steps = keeping_output(vec![step]);
        let gate = run_gate_report(dir, &steps, &Limiter::default(), &Sandbox::default()).gate;
        tell_outcomes(&journal.sender(), ("U-1", "abc"), dir, &gate);
        Ok(())
    }

    #[test]
    fn a_run_of_tests_journals_one_test_outcomes_event_with_the_commit_as_input()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "outcomes")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        run_forty(&dir, &journal, "fail")?;
        journal.record(&mut core, "demo");
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let found: Vec<_> = events.filter(|event| event.kind.starts_with("test_outcome")).collect();
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].kind.as_str(), found[0].commit.as_deref()),
            ("test_outcomes", Some("abc"))
        );
        let data = found[0].data.clone().unwrap_or_default();
        assert_eq!(
            (&data["input"], &data["passed"], &data["failed"]),
            (&json!("abc"), &json!(39), &json!(1))
        );
        assert_eq!(data["failing"], json!(["t1"]));
        // A gate with no outcome line sends nothing.
        let empty = Gate { steps: Vec::new() };
        tell_outcomes(&journal.sender(), ("U-1", "abc"), &dir, &empty);
        assert!(journal.receiver.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn a_test_that_failed_then_passes_on_one_commit_is_quarantined_with_old_events_read()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "flaky")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        crate::firststart::prepare(&mut core)?;
        let owner = kapel_journal::Who {
            role: kapel_model::Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let kind = kapel_project::card::ProjectKind::New;
        let registered = crate::wire_register::register_event(core.events_after(0), "demo", kind, owner.clone())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        kapel_wire::projectlife::switch_project_system(&mut core, "demo", owner, "default")
            .map_err(|e| format!("{e:?}"))?;
        // An old journal holds one event per test: t2 gave two outcomes on one input.
        for pass in [true, false] {
            let mut event = program_event("demo", "test_outcome", None);
            event.data = Some(json!({"test": "t2", "input": "old", "pass": pass}));
            core.record(event)?;
        }
        // The setting flaky_quarantine is on by default.
        for t1 in ["fail", "pass"] {
            run_forty(&dir, &journal, t1)?;
            journal.record(&mut core, "demo");
        }
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let found: Vec<_> = events.filter(|event| event.kind == "test_outcomes").collect();
        assert_eq!(found.len(), 2);
        let second = found[1].data.clone().unwrap_or_default();
        assert_eq!(second["now_passing"], json!(["t1"]));
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let mut named: Vec<_> = events
            .filter(|e| e.kind == "test_quarantined")
            .filter_map(|e| e.data.as_ref()?["test"].as_str())
            .collect();
        named.sort_unstable();
        assert_eq!(named, ["t1", "t2"]);
        Ok(())
    }
}

#[cfg(test)]
mod line_tests {
    use super::*;

    fn step(name: &str, run: &str) -> Step {
        Step {
            name: name.to_owned(),
            run: run.to_owned(),
            heavy: true,
            timeout_secs: 30,
        }
    }

    #[test]
    fn a_windows_step_is_one_line_that_keeps_both_streams() {
        let check = format!("{SYSTEM_CHECK}size");
        let steps = vec![step("tests", "a & b"), step(&check, "a \"b|c\" && (d <e >f ^g)\r\n")];
        let built = keeping_output_on(true, steps);
        let plain = r#"cmd.exe /d /s /c ^"a ^& b^" > .git\kapel-step-output-0 2>&1"#;
        assert_eq!(built[0].run, plain);
        let line = r#"cmd.exe /d /s /c ^"a ^"b^|c^" ^&^& ^(d ^<e ^>f ^^g^)^" > .git\kapel-step-output-1 2>&1"#;
        assert_eq!(built[1].run, line);
        let two = keeping_output_on(true, vec![step(&check, "a\nb")]);
        assert!(two[0].run.contains('\n'));
        let read = r"type .git\kapel-step-output-2 > .git\kapel-check-copy";
        assert_eq!(read_step(true, 2).run, read);
        assert_eq!(read_step(false, 2).run, "cat .git/kapel-step-output-2");
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_shell_keeps_both_streams_and_the_exit_code() -> Result<(), Box<dyn std::error::Error>> {
        use std::os::windows::process::CommandExt;

        let dir = crate::testdir::TestDir::new("kapel-findings", "cmd")?;
        fs::create_dir(dir.join(".git"))?;
        let shell = |line: &str| {
            let mut command = std::process::Command::new("cmd.exe");
            command.raw_arg(format!(r#"/d /s /c "{line}""#));
            command.current_dir(&*dir).status()
        };
        let script = r#"echo "a & (b)"& (echo err)>&2& exit 3"#;
        assert_eq!(shell(&windows_keeping(script, &output_of(true, 0)))?.code(), Some(3));
        assert_eq!(shell(&read_step(true, 0).run)?.code(), Some(0));
        let copy = fs::read_to_string(dir.join(WINDOWS_COPY))?;
        assert_eq!(copy.lines().collect::<Vec<_>>(), [r#""a & (b)""#, "err"]);
        Ok(())
    }
}
