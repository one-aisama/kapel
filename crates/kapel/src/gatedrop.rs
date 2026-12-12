//! Stored unit gates that are not reused: a gate with a missing tool, a gate released to run again and a gate run again (R-055).

use kapel_journal::{Event, Recorded};

use crate::gatecache::KIND;

const MISSING: [&str; 5] = [
    "no module named",
    "command not found",
    "not found in the gate environment",
    "is not in the gate environment",
    "cannot find module",
];

const PLANNED: &str = "gate_tests_planned";

const RELEASED: &str = "inbox_item_answered";

/// The place in `events` of the latest answer that releases `unit` to run again.
pub fn released_at(events: &[Recorded], unit: &str) -> Option<usize> {
    let released = |e: &Event| e.kind == RELEASED && e.data.as_ref().is_some_and(|d| d["unit_to_release"] == unit);
    events.iter().rposition(|r| released(r.event()))
}

/// Whether a later run of the gate of `commit` was started after the event at `at`.
pub fn run_again_after(events: &[Recorded], at: usize, project: &str, unit: &str, commit: &str) -> bool {
    let again = |e: &Event| {
        e.kind == PLANNED
            && e.project == project
            && e.unit.as_deref() == Some(unit)
            && e.commit.as_deref() == Some(commit)
    };
    events.iter().skip(at + 1).any(|r| again(r.event()))
}

/// Whether a step output of the gate stored at `at` showed a missing module or tool, journaled before or after it.
pub fn missing_tool_after(events: &[Recorded], at: usize, unit: &str, commit: &str) -> bool {
    let of_gate =
        |r: &&Recorded| r.event().unit.as_deref() == Some(unit) && r.event().commit.as_deref() == Some(commit);
    let starts = |e: &Event| e.kind == PLANNED;
    let gate: Vec<_> = events.iter().enumerate().filter(|(_, r)| of_gate(r)).collect();
    let from = gate.iter().rev().find(|(i, r)| *i < at && starts(r.event()));
    let from = from.map_or(at, |(i, _)| *i);
    let ends = |(i, r): &&(usize, &Recorded)| *i > at && (starts(r.event()) || r.event().kind == KIND);
    let to = gate.iter().find(ends).map_or(events.len(), |(i, _)| *i);
    let shows = |e: &Event| {
        let output = e
            .data
            .as_ref()
            .and_then(|d| d["output"].as_str())
            .unwrap_or_default()
            .to_lowercase();
        MISSING.iter().any(|text| output.contains(text))
    };
    let mut outputs = gate
        .iter()
        .filter(|(i, _)| (from..to).contains(i))
        .map(|(_, r)| r.event());
    outputs.any(|e| e.kind == "gate_step_output" && shows(e))
}

#[cfg(test)]
mod tests {
    use crate::gatecache::GateInput;
    use crate::recover::program_event;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_gate::steps::{Gate, StepResult};
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn input(key: &str) -> GateInput {
        GateInput::new(key, "U-1", vec!["cargo test".to_owned()])
    }

    fn red() -> Gate {
        Gate {
            steps: vec![StepResult {
                name: "lint".to_owned(),
                exit: Some(1),
            }],
        }
    }

    fn put(core: &mut Core, kind: &str, data: Value) -> R {
        let mut event = program_event("p", kind, Some("U-1"));
        event.data = Some(data);
        event.commit = Some("c1".to_owned());
        core.record(event)?;
        Ok(())
    }

    fn store(core: &mut Core, input: &GateInput) -> R {
        let data = input.data(&red(), core.events_after(0), "c1");
        put(core, "unit_gate_ran", data.ok_or("not stored")?)
    }

    fn found(core: &Core, input: &GateInput) -> bool {
        input.find(core.events_after(0), "p", "c1").is_some()
    }

    #[test]
    fn a_red_with_a_missing_module_step_is_not_reused_and_a_later_good_gate_is() -> R {
        let dir = TestDir::new("kapel-gatedrop", "missing")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = input("k");
        store(&mut core, &input)?;
        put(
            &mut core,
            "gate_step_output",
            json!({"step": "lint", "output": "No module named ruff"}),
        )?;
        assert!(!found(&core, &input));
        store(&mut core, &input)?;
        assert!(found(&core, &input));
        Ok(())
    }

    #[test]
    fn a_missing_module_output_journaled_before_the_stored_gate_counts() -> R {
        let dir = TestDir::new("kapel-gatedrop", "before")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = input("k");
        put(&mut core, "gate_tests_planned", json!({"tests": ["lint"]}))?;
        put(
            &mut core,
            "gate_step_output",
            json!({"step": "lint", "output": "No module named ruff"}),
        )?;
        let ran = json!({"env_version": "k", "commands": ["cargo test"], "steps": [{"name": "lint", "exit": 1}]});
        put(&mut core, "unit_gate_ran", ran)?;
        assert!(!found(&core, &input));
        put(&mut core, "gate_tests_planned", json!({"tests": ["lint"]}))?;
        store(&mut core, &input)?;
        assert!(found(&core, &input));
        Ok(())
    }

    #[test]
    fn no_data_is_stored_for_a_red_whose_missing_tool_output_is_journaled_first() -> R {
        let dir = TestDir::new("kapel-gatedrop", "unstored")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = input("k");
        put(&mut core, "gate_tests_planned", json!({"tests": ["lint"]}))?;
        put(
            &mut core,
            "gate_step_output",
            json!({"step": "lint", "output": "No module named ruff"}),
        )?;
        assert!(input.data(&red(), core.events_after(0), "c1").is_none());
        Ok(())
    }

    #[test]
    fn data_is_stored_for_a_red_without_a_missing_tool_output_in_its_window() -> R {
        let dir = TestDir::new("kapel-gatedrop", "stored")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = input("k");
        put(&mut core, "gate_tests_planned", json!({"tests": ["lint"]}))?;
        put(
            &mut core,
            "gate_step_output",
            json!({"step": "lint", "output": "No module named ruff"}),
        )?;
        put(&mut core, "gate_tests_planned", json!({"tests": ["lint"]}))?;
        put(
            &mut core,
            "gate_step_output",
            json!({"step": "lint", "output": "style error"}),
        )?;
        assert!(input.data(&red(), core.events_after(0), "c1").is_some());
        Ok(())
    }

    #[test]
    fn a_release_drops_the_stored_gate_and_a_later_gate_of_the_same_commit_is_reused() -> R {
        let dir = TestDir::new("kapel-gatedrop", "release")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = input("k");
        store(&mut core, &input)?;
        assert!(found(&core, &input));
        put(
            &mut core,
            "inbox_item_answered",
            json!({"item_id": "i", "unit_to_release": "U-1"}),
        )?;
        assert!(!found(&core, &input));
        store(&mut core, &input)?;
        assert!(found(&core, &input));
        Ok(())
    }

    #[test]
    fn a_later_run_without_a_stored_result_hides_the_red_and_its_stored_green_is_found() -> R {
        let dir = TestDir::new("kapel-gatedrop", "again")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = input("k");
        store(&mut core, &input)?;
        assert!(found(&core, &input));
        put(&mut core, "gate_tests_planned", json!({"tests": ["lint"]}))?;
        assert!(!found(&core, &input));
        let mut green = red();
        green.steps[0].exit = Some(0);
        let data = input.data(&green, core.events_after(0), "c1").ok_or("not stored")?;
        put(&mut core, "unit_gate_ran", data)?;
        assert_eq!(input.find(core.events_after(0), "p", "c1"), Some(green));
        Ok(())
    }

    #[test]
    fn a_red_stored_for_an_old_environment_key_is_not_found_for_the_prepared_again_one() -> R {
        let dir = TestDir::new("kapel-gatedrop", "live")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let deps = dir.join("deps");
        let prepare = |version: &str, packages: &[&str]| -> R {
            let venv = deps.join("py-abc");
            let site = venv.join("lib/python3.12/site-packages");
            std::fs::create_dir_all(&site)?;
            std::fs::write(venv.join("pyvenv.cfg"), format!("version = {version}\n"))?;
            packages
                .iter()
                .try_for_each(|name| std::fs::create_dir_all(site.join(format!("{name}.dist-info"))))?;
            std::fs::write(venv.join("done"), "")?;
            Ok(())
        };
        let key = || format!("deps:{}", crate::gateenv::identity(&deps));
        prepare("3.12.1", &["pytest-8.0"])?;
        let before = key();
        store(&mut core, &input(&before))?;
        assert!(found(&core, &input(&before)));
        prepare("3.12.2", &["pytest-8.0", "ruff-0.5"])?;
        assert!(!found(&core, &input(&key())));
        Ok(())
    }
}
