//! A unit gate result journaled and reused for the same commit, environment and commands (R-055).

use kapel_gate::steps::{Gate, StepResult};
use kapel_journal::{Event, Recorded};
use kapel_metrics::settings::Settings;
use kapel_model::RunOutcome;
use kapel_wire::gatefp::gate_env_key;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::systemchecks::system_checks;
use serde_json::{Value, json};

const KIND: &str = "unit_gate_ran";

/// The kind of the event that starts a unit gate without a result again.
pub const RETRIED: &str = "gate_retried";

/// The number of the next further try of a gate of `commit` that gave no result; None once the
/// setting device_loss_retries allows no more (R-064).
pub fn next_try(events: &[Recorded], project: &str, unit: &str, commit: &str) -> Option<u64> {
    let name = "device_loss_retries";
    let limit = settings_from_events(events, project)
        .ok()
        .and_then(|settings| settings.get(name))
        .or_else(|| Settings::default_of(name))
        .unwrap_or_default();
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
    commands: Vec<String>,
}

impl GateInput {
    /// None when the checks of the unit's system cannot be told: nothing is reused or stored then.
    pub fn of(
        project: &str,
        env_version: &str,
        unit: &str,
        events: &[Recorded],
        commands: Vec<String>,
    ) -> Option<Self> {
        let checks = system_checks(project, unit, events).ok()?;
        let env_version = gate_env_key(env_version, &checks);
        Some(Self { env_version, commands })
    }

    /// The data of the event that stores `gate`; None for a gate without a result.
    pub fn data(&self, gate: &Gate) -> Option<Value> {
        if gate.outcome() == RunOutcome::NoResult {
            return None;
        }
        let steps = gate.steps.iter();
        let steps: Vec<_> = steps.map(|s| json!({"name": s.name, "exit": s.exit})).collect();
        Some(json!({"env_version": self.env_version, "commands": self.commands, "steps": steps}))
    }

    /// The latest stored gate of the project for `commit` on this input.
    pub fn find(&self, events: &[Recorded], project: &str, commit: &str) -> Option<Gate> {
        let (env_version, commands) = (json!(self.env_version), json!(self.commands));
        let mut events = events.iter().rev().map(Recorded::event);
        let same = |e: &&Event| {
            let data = e.data.as_ref();
            e.kind == KIND
                && e.project == project
                && e.commit.as_deref() == Some(commit)
                && data.is_some_and(|d| d["env_version"] == env_version && d["commands"] == commands)
        };
        let steps = events.find(same)?.data.as_ref()?["steps"].as_array()?;
        let step = |s: &Value| {
            let name = s["name"].as_str()?.to_owned();
            let exit = s["exit"].as_i64().and_then(|code| i32::try_from(code).ok());
            Some(StepResult { name, exit })
        };
        let steps = steps.iter().map(step).collect::<Option<_>>()?;
        Some(Gate { steps })
    }
}
