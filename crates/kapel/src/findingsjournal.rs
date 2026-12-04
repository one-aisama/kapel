//! The findings of a red system check of a handed-in unit, journaled with their place (R-145).

use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use kapel_core::core::Core;
use kapel_gate::place::{Finding, Place, findings};
use kapel_gate::steps::Gate;
use kapel_runs::local::{Limiter, Step};
use kapel_runs::sandbox::Sandbox;
use serde_json::{Value, json};

use crate::feed::{FeedParts, program_event, write};
use crate::gatejob::SYSTEM_CHECK;
use crate::stepoutput::run_step;

/// What one red system check found in a commit of a unit.
pub(crate) struct CheckFindings {
    unit: String,
    commit: String,
    check: String,
    findings: Vec<Finding>,
}

/// Runs the red system check of `gate`, if there is one, once more in the gate's clone to read the
/// end of its output, and sends the findings in it. The result of the gate stays as it is.
pub(crate) fn tell(
    to: &Sender<CheckFindings>,
    (unit, commit): (&str, &str),
    folder: &Path,
    steps: &[Step],
    gate: &Gate,
    limiter: &Limiter,
    sandbox: &Sandbox,
) {
    let failed = gate.failed_steps();
    let red = steps.iter().find_map(|step| {
        let check = step.name.strip_prefix(SYSTEM_CHECK)?;
        failed.contains(&step.name.as_str()).then_some((check, step))
    });
    let Some((check, step)) = red else {
        return;
    };
    let ended = run_step(folder, step.clone(), limiter, sandbox);
    if ended.exit.is_none() {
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
    pub(crate) fn record(&self, core: &mut Core, parts: &FeedParts) {
        for found in self.receiver.try_iter() {
            let places: Vec<Value> = found.findings.iter().map(data_of).collect();
            let data = json!({"check": found.check, "findings": places});
            let mut event = program_event(parts, "check_findings", &found.unit, data);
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
    use std::sync::Arc;

    use kapel_runs::local::run_gate_report;
    use kapel_wire::systemchecks::SystemCheck;

    use super::*;
    use crate::gatejob::with_system_checks;
    use crate::testdir::TestDir;

    #[test]
    fn a_red_check_gives_an_event_with_file_and_line() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-findings", "red")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let project = r#"
            name = "demo"
            plan = "plan.toml"
            requirements = "requirements.md"
            main_branch = "main"
            units_folder = "units"
            required_systems = ["linux"]
            env_version = "1"
            roles.executor = { model = "model-a", effort = "medium" }
            roles.reviewer = { model = "model-b", effort = "high" }
        "#;
        let plan =
            "wave = 1\n[[unit]]\nid = \"U-1\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"";
        let parts = FeedParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?,
            host: Arc::new(crate::host::Host::new()?),
            limiter: Limiter::default(),
            assumed: None,
        };
        let journal = FindingsJournal::default();
        let (limiter, sandbox) = (Limiter::default(), Sandbox::default());
        for script in ["echo 'finding: src/a.rs:12 | long line'; exit 1", "echo plain; exit 1"] {
            let check = SystemCheck {
                id: "size".to_owned(),
                script: script.to_owned(),
            };
            let steps = with_system_checks(Vec::new(), "", Ok(vec![check]), 30);
            let gate = run_gate_report(&dir, &steps, &limiter, &sandbox).gate;
            let to = journal.sender();
            tell(&to, ("U-1", "abc"), &dir, &steps, &gate, &limiter, &sandbox);
        }
        journal.record(&mut core, &parts);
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
