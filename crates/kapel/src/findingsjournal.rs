//! The findings of a red system check of a handed-in unit, journaled with their place (R-145).

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use kapel_core::core::Core;
use kapel_gate::place::{Finding, Place, findings};
use kapel_gate::steps::Gate;
use kapel_runs::local::{Limiter, Step};
use kapel_runs::sandbox::Sandbox;
use serde_json::{Value, json};

use crate::feed::write;
use crate::gatejob::SYSTEM_CHECK;
use crate::recover::program_event;
use crate::stepoutput::run_step;

/// Where each system check of a gate leaves its output: in the clone, outside its work tree.
const OUTPUT: &str = ".git/kapel-check-output";

/// `steps` where each system check sends both its streams to [`OUTPUT`]; its exit code stays.
pub(crate) fn keeping_output(mut steps: Vec<Step>) -> Vec<Step> {
    // On Windows a step is one line of `cmd.exe`, so it is left as it is.
    let checks = steps.iter_mut().filter(|step| step.name.starts_with(SYSTEM_CHECK));
    for step in checks.filter(|_| !cfg!(windows)) {
        step.run = format!("exec > {OUTPUT} 2>&1\n{}", step.run);
    }
    steps
}

/// What one red system check found in a commit of a unit.
pub(crate) struct CheckFindings {
    unit: String,
    commit: String,
    check: String,
    findings: Vec<Finding>,
}

/// Reads the end of the output that the red system check of `gate`, if there is one, left in the
/// gate's clone, and sends the findings in it. No check runs again.
pub(crate) fn tell(
    to: &Sender<CheckFindings>,
    (unit, commit): (&str, &str),
    folder: &Path,
    gate: &Gate,
    limiter: &Limiter,
    sandbox: &Sandbox,
) {
    let failed = gate.failed_steps();
    let Some(check) = failed.iter().find_map(|name| name.strip_prefix(SYSTEM_CHECK)) else {
        return;
    };
    let read = Step {
        name: "findings".to_owned(),
        run: format!("cat {OUTPUT}"),
        heavy: false,
        timeout_secs: 30,
    };
    // Read inside the sandbox, so a link left there leads nowhere outside; nothing to prepare.
    let mut sandbox = sandbox.clone();
    sandbox.prepare.clear();
    let ended = run_step(folder, read, limiter, &sandbox);
    if ended.exit != Some(0) {
        eprintln!("kapel: no findings of the check {check:?}: its output cannot be had");
        return;
    }
    let findings = findings(&ended.output.unwrap_or_default());
    if findings.is_empty() {
        return;
    }
    let (unit, commit, check) = (unit.to_owned(), commit.to_owned(), check.to_owned());
    // A feed that is gone journals nothing any more.
    drop(to.send(CheckFindings {
        unit,
        commit,
        check,
        findings,
    }));
}

/// The findings the gate threads of one feed have sent and that wait for the journal.
pub(crate) struct FindingsJournal {
    sender: Sender<CheckFindings>,
    receiver: Receiver<CheckFindings>,
}

impl Default for FindingsJournal {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self { sender, receiver }
    }
}

impl FindingsJournal {
    pub(crate) fn sender(&self) -> Sender<CheckFindings> {
        self.sender.clone()
    }

    /// Journals an event check_findings for each red check sent so far; the journal replaces secrets.
    pub(crate) fn record(&self, core: &mut Core, project: &str) {
        for found in self.receiver.try_iter() {
            let places: Vec<Value> = found.findings.iter().map(data_of).collect();
            let data = json!({"check": found.check, "findings": places});
            let mut event = program_event(project, "check_findings", Some(&found.unit));
            event.data = Some(data);
            event.commit = Some(found.commit);
            write(core, event);
        }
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
}
