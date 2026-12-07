//! Red system checks count as triggers; "did not help" commands of the owner become marks (R-089, R-097).

use kapel_core::core::Core;
use kapel_gate::steps::Gate;
use kapel_model::Role;
use kapel_wire::helpwire::{mark_not_helped, record_trigger};
use serde_json::{Value, json};

use crate::recover::program_event;

/// Records a trigger for every system check step of the gate that ended red.
pub fn record_triggers(core: &mut Core, project: &str, gate: &Gate) {
    for step in &gate.steps {
        let red = step.exit.is_some_and(|code| code != 0);
        if let (true, Some(id)) = (red, step.name.strip_prefix("system check ")) {
            drop(record_trigger(core, project, id));
        }
    }
}

/// Applies each `check_not_helped` command of the project that no mark or refusal names as its cause, once.
pub fn apply_not_helped(core: &mut Core, project: &str) {
    let events = core.events_after(0);
    let done: Vec<u64> = events
        .iter()
        .filter(|r| matches!(r.event().kind.as_str(), "check_marked" | "check_mark_refused"))
        .filter_map(|r| r.event().cause)
        .collect();
    let text = |args: &Value, key: &str| args[key].as_str().unwrap_or_default().to_owned();
    let commands: Vec<(u64, String, String)> = events
        .iter()
        .map(|r| r.event())
        .filter(|e| e.kind == "owner_command" && !done.contains(&e.seq))
        .filter_map(|e| e.data.as_ref().map(|d| (e.seq, &d["command"], &d["args"])))
        .filter(|(_, command, args)| *command == "check_not_helped" && args["project"] == project)
        .map(|(seq, _, args)| (seq, text(args, "check"), text(args, "reason")))
        .collect();
    for (seq, check, reason) in commands {
        let Err(error) = mark_not_helped(core, project, &check, &reason, Role::Owner, Some(seq)) else {
            continue;
        };
        let mut refused = program_event(project, "check_mark_refused", None);
        refused.data = Some(json!({"check": check, "why": error.to_string()}));
        refused.cause = Some(seq);
        drop(core.record(refused));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_gate::steps::StepResult;

    fn kinds(core: &Core) -> Vec<String> {
        core.events_after(0).iter().map(|r| r.event().kind.clone()).collect()
    }

    #[test]
    fn a_red_system_check_triggers_and_a_command_marks_it_once() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-help-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let step = |name: &str, exit| StepResult {
            name: name.to_owned(),
            exit: Some(exit),
        };
        let gate = Gate {
            steps: vec![
                step("system check style", 1),
                step("system check ok", 0),
                step("build", 1),
            ],
        };
        record_triggers(&mut core, "p", &gate);
        let args = json!({"project": "p", "check": "style", "reason": "noise"});
        core.record_owner_command("check_not_helped", &args)?;
        let bad = json!({"project": "p", "check": "leaks", "reason": "noise"});
        core.record_owner_command("check_not_helped", &bad)?;
        for _ in 0..2 {
            apply_not_helped(&mut core, "p");
        }
        let kinds = kinds(&core);
        let count = |kind: &str| kinds.iter().filter(|k| *k == kind).count();
        assert_eq!(
            (
                count("check_triggered"),
                count("check_marked"),
                count("check_mark_refused")
            ),
            (1, 1, 1)
        );
        assert!(!kinds.iter().any(|k| k.starts_with("inbox_item")));
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let refused = events.find(|e| e.kind == "check_mark_refused");
        let why = refused.and_then(|e| e.data.as_ref()).map(|d| d["why"].clone());
        let want = "there would be more marks than times the check was triggered";
        assert_eq!(why, Some(json!(want)));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
