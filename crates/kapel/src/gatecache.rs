//! A unit gate result journaled and reused for the same commit, environment and commands (R-055).

use kapel_gate::steps::{Gate, StepResult};
use kapel_journal::{Event, Recorded};
use kapel_model::RunOutcome;
use kapel_wire::settingslog::device_loss_retries;
use kapel_wire::systemchecks::system_checks_at;
use serde_json::{Value, json};
use std::path::Path;

use crate::gatedrop;
use crate::reviews::ReviewCtx;

pub(crate) const KIND: &str = "unit_gate_ran";

/// The kind of the event that starts a unit gate without a result again.
pub const RETRIED: &str = "gate_retried";

/// The number of the next further try of a gate of `commit` that gave no result; None once the
/// setting device_loss_retries allows no more (R-064).
pub fn next_try(events: &[Recorded], project: &str, unit: &str, commit: &str) -> Option<u64> {
    let limit = device_loss_retries(events, project);
    let same = |e: &&Event| {
        e.kind == RETRIED
            && e.project == project
            && e.unit.as_deref() == Some(unit)
            && e.commit.as_deref() == Some(commit)
    };
    let done = events.iter().map(Recorded::event).filter(same).count() as u64;
    (done < limit).then_some(done + 1)
}

/// What a unit gate runs on besides the commit.
pub struct GateInput {
    env_version: String,
    unit: String,
    commands: Vec<String>,
}

impl GateInput {
    /// None when the checks of the unit's system cannot be told: nothing is reused or stored then.
    pub fn of(
        ctx: &ReviewCtx,
        base: &str,
        unit: &str,
        events: &[Recorded],
        commands: Vec<String>,
        data_home: &Path,
    ) -> Option<Self> {
        let checks = system_checks_at(ctx.project, unit, events, ctx.repo, base).ok()?;
        let env_version = crate::gateenv::key(ctx, &checks, data_home);
        Some(Self::new(&env_version, unit, commands))
    }

    pub(crate) fn new(env_version: &str, unit: &str, commands: Vec<String>) -> Self {
        Self {
            env_version: env_version.to_owned(),
            unit: unit.to_owned(),
            commands,
        }
    }

    /// The environment key computed once for this gate.
    pub fn env_version(&self) -> &str {
        &self.env_version
    }

    /// The data of the event that stores `gate`; None for a gate without a result or with a missing tool in `events`.
    pub fn data(&self, gate: &Gate, events: &[Recorded], commit: &str) -> Option<Value> {
        if gate.outcome() == RunOutcome::NoResult
            || gatedrop::missing_tool_after(events, events.len(), &self.unit, commit)
        {
            return None;
        }
        let steps = gate.steps.iter();
        let steps: Vec<_> = steps.map(|s| json!({"name": s.name, "exit": s.exit})).collect();
        Some(json!({"env_version": self.env_version, "commands": self.commands, "steps": steps}))
    }

    /// The latest stored gate of the project for `commit` on this input, unless the gate was run again since.
    pub fn find(&self, events: &[Recorded], project: &str, commit: &str) -> Option<Gate> {
        let (env_version, commands) = (json!(self.env_version), json!(self.commands));
        let same = |e: &Event| {
            let data = e.data.as_ref();
            e.kind == KIND
                && e.project == project
                && e.commit.as_deref() == Some(commit)
                && data.is_some_and(|d| d["env_version"] == env_version && d["commands"] == commands)
        };
        let at = events.iter().rposition(|r| same(r.event()))?;
        let dropped = gatedrop::released_at(events, &self.unit).is_some_and(|drop| drop > at);
        if dropped
            || gatedrop::run_again_after(events, at, project, &self.unit, commit)
            || gatedrop::missing_tool_after(events, at, &self.unit, commit)
        {
            return None;
        }
        let steps = events[at].event().data.as_ref()?["steps"].as_array()?;
        let step = |s: &Value| {
            let name = s["name"].as_str()?.to_owned();
            let exit = s["exit"].as_i64().and_then(|code| i32::try_from(code).ok());
            Some(StepResult { name, exit })
        };
        let steps = steps.iter().map(step).collect::<Option<_>>()?;
        Some(Gate { steps })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remoteclone::core_git;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_device::card::Os;
    use kapel_project::card::ProjectKind;
    use kapel_project::systemuse::given_out_event;
    use kapel_system::shipped::DEFAULT_SYSTEM;
    use kapel_wire::projectlife::switch_project_system;

    #[test]
    fn the_env_key_covers_the_checks_for_a_user_interface() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-gatecache", "ui")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let owner: kapel_journal::Who = serde_json::from_value(json!({"role": "owner"}))?;
        let registered = register_event(core.events_after(0), "p", ProjectKind::New, owner.clone())?;
        core.record(registered.ok_or("registered twice")?.1)?;
        switch_project_system(&mut core, "p", owner, DEFAULT_SYSTEM)?;
        let given = given_out_event("p", "U-1", core.events_after(0)).ok_or("no system")?;
        core.record(given)?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".kapel"))?;
        core_git(&repo, &["init", "-q"])?;
        let ctx = ReviewCtx {
            repo: &repo,
            project: "p",
            env_version: "env-1",
            system: Os::Linux,
        };
        let key = |text: &str| -> Result<String, Box<dyn std::error::Error>> {
            std::fs::write(repo.join(".kapel/project.toml"), text)?;
            core_git(&repo, &["add", "-A"])?;
            let ident = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
            core_git(&repo, &[&ident[..], &["commit", "-q", "-m", "p"]].concat())?;
            let input = GateInput::of(&ctx, "HEAD", "U-1", core.events_after(0), Vec::new(), &repo);
            Ok(input.ok_or("no checks")?.env_version)
        };
        assert_ne!(key("user_interface = false\n")?, key("user_interface = true\n")?);
        let input = GateInput::of(&ctx, "HEAD", "U-1", core.events_after(0), Vec::new(), &repo).ok_or("no checks")?;
        assert!(input.env_version().ends_with("+deps:unprepared"));
        let gate = Gate::planned(["a"]);
        let gate = Gate {
            steps: vec![StepResult {
                exit: Some(0),
                ..gate.steps[0].clone()
            }],
        };
        let data = input.data(&gate, core.events_after(0), "c").ok_or("no data")?;
        assert_eq!(data["env_version"], input.env_version());
        Ok(())
    }
}
