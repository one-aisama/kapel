//! The journal entries on the tests of a unit gate: which are planned, start and how they ended (R-104).

use std::sync::mpsc::Receiver;

use kapel_core::core::Core;
use kapel_gate::steps::Gate;
use kapel_journal::Recorded;
use serde_json::{Value, json};

use crate::reviews::{ReviewCtx, program_event, record};

/// Records the names of the steps of a gate of `commit` that was just started.
pub(crate) fn planned(core: &mut Core, ctx: &ReviewCtx, unit: &str, commit: &str, names: &[String]) {
    write(core, ctx, "gate_tests_planned", unit, commit, json!({"tests": names}));
}

/// Records each step name the running gate of `commit` has sent since the last call.
pub(crate) fn started(core: &mut Core, ctx: &ReviewCtx, unit: &str, commit: &str, names: &Receiver<String>) {
    for name in names.try_iter() {
        write(core, ctx, "gate_test_started", unit, commit, json!({"test": name}));
    }
}

/// Records each step of a gate run of `commit` with its exit code; null for a step that did not run.
pub(crate) fn finished(core: &mut Core, ctx: &ReviewCtx, unit: &str, commit: &str, gate: &Gate) {
    let steps = gate.steps.iter();
    let tests: Vec<_> = steps.map(|s| json!({"name": s.name, "exit": s.exit})).collect();
    write(core, ctx, "gate_tests_finished", unit, commit, json!({"tests": tests}));
}

/// Records the end of a gate of `commit` whose thread panicked: each step of its latest plan, none with an exit code.
pub(crate) fn panicked(core: &mut Core, ctx: &ReviewCtx, unit: &str, commit: &str) {
    let mut events = core.events_after(0).iter().rev().map(Recorded::event);
    let plan = events.find(|e| {
        e.kind == "gate_tests_planned"
            && e.project == ctx.project
            && e.unit.as_deref() == Some(unit)
            && e.commit.as_deref() == Some(commit)
    });
    let names = plan.and_then(|e| e.data.as_ref()?.get("tests")?.as_array());
    let names = names.into_iter().flatten();
    let tests: Vec<_> = names.map(|name| json!({"name": name, "exit": null})).collect();
    write(core, ctx, "gate_tests_finished", unit, commit, json!({"tests": tests}));
}

fn write(core: &mut Core, ctx: &ReviewCtx, kind: &str, unit: &str, commit: &str, data: Value) {
    let mut event = program_event(ctx, kind, unit, data);
    event.commit = Some(commit.to_owned());
    record(core, event);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reviews::Reviews;
    use crate::testdir::TestDir;
    use kapel_device::card::Os;
    use kapel_gate::steps::StepResult;
    use kapel_runs::local::GateRun;
    use std::error::Error;
    use std::path::Path;
    use std::time::{Duration, Instant};

    #[test]
    fn a_green_and_a_red_gate_journal_their_tests_and_results() -> Result<(), Box<dyn Error>> {
        for (label, first, second) in [("green", 0, Some(0)), ("red", 1, None)] {
            let dir = TestDir::new("kapel-gatetests", label)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let handed_in = json!({"seq": 0, "kind": "result_handed_in", "project": "p",
                "who": {"role": "executor"}, "data": {"unit": "U-1", "commit": "c1", "session": "1"}});
            core.record(serde_json::from_value(handed_in)?)?;
            let ctx = ReviewCtx {
                repo: Path::new("repo"),
                project: "p",
                env_version: "env-1",
                system: Os::Linux,
            };
            let mut reviews = Reviews::default();
            reviews.handed_in("U-1", "c1", "b0");
            let commands = |_: &[Recorded], _: &str| {
                let step = |name: &str| (name.to_owned(), format!("run {name}"));
                vec![step("build"), step("test")]
            };
            let step = |name: &str, exit| StepResult {
                name: name.to_owned(),
                exit,
            };
            let steps = vec![step("build", Some(first)), step("test", second)];
            let found = |core: &Core| {
                let events = core.events_after(0).iter().map(Recorded::event);
                let ours = events.filter(|e| e.kind.starts_with("gate_test"));
                let entry =
                    |e: &kapel_journal::Event| (e.kind.clone(), e.unit.clone(), e.commit.clone(), e.data.clone());
                ours.map(entry).collect::<Vec<_>>()
            };
            while !found(&core).iter().any(|entry| entry.0 == "gate_tests_finished") {
                reviews.advance_reusing(
                    &mut core,
                    &ctx,
                    &commands,
                    &|_, _, _| Vec::new(),
                    &mut |_, _, _, _, started| {
                        // A red first step leaves the second one not started.
                        let names = if first == 0 { &["build", "test"][..] } else { &["build"] };
                        names.iter().for_each(|name| drop(started.send((*name).to_owned())));
                        let gate = Gate { steps: steps.clone() };
                        std::thread::spawn(|| GateRun {
                            gate,
                            prepare_output: None,
                            crashed: Vec::new(),
                            limiter_busy: false,
                            unstarted: Vec::new(),
                            missing_tools: Vec::new(),
                            missing_steps: Vec::new(),
                        })
                    },
                );
                std::thread::yield_now();
            }
            let entry = |kind: &str, data: Value| (kind.to_owned(), Some("U-1".into()), Some("c1".into()), Some(data));
            let results = json!([{"name": "build", "exit": first}, {"name": "test", "exit": second}]);
            let mut want = vec![
                entry("gate_tests_planned", json!({"tests": ["build", "test"]})),
                entry("gate_test_started", json!({"test": "build"})),
            ];
            if first == 0 {
                want.push(entry("gate_test_started", json!({"test": "test"})));
            }
            want.push(entry("gate_tests_finished", json!({"tests": results})));
            assert_eq!(found(&core), want);
        }
        Ok(())
    }

    #[test]
    fn a_panicked_gate_thread_journals_a_finished_entry_for_its_planned_tests() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("kapel-gatetests", "panic")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let handed_in = json!({"seq": 0, "kind": "result_handed_in", "project": "p",
            "who": {"role": "executor"}, "data": {"unit": "U-1", "commit": "c1", "session": "1"}});
        core.record(serde_json::from_value(handed_in)?)?;
        let ctx = ReviewCtx {
            repo: Path::new("repo"),
            project: "p",
            env_version: "env-1",
            system: Os::Linux,
        };
        // An earlier plan of the same commit, which the latest one replaces.
        planned(&mut core, &ctx, "U-1", "c1", &["old".to_owned()]);
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", "c1", "b0");
        let commands = |_: &[Recorded], _: &str| {
            let step = |name: &str| (name.to_owned(), format!("run {name}"));
            vec![step("build"), step("test")]
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while !core.events_after(0).iter().any(|r| r.event().kind == "review_failed") {
            assert!(
                Instant::now() < deadline,
                "the panicked gate thread led to no review_failed event within 60 s"
            );
            reviews.advance_reusing(
                &mut core,
                &ctx,
                &commands,
                &|_, _, _| Vec::new(),
                &mut |_, _, _, _, _| {
                    // Unwinds like a panic, without the message of the panic hook.
                    std::thread::spawn(|| std::panic::resume_unwind(Box::new("gate")))
                },
            );
            std::thread::yield_now();
        }
        let events = core.events_after(0).iter().map(Recorded::event);
        let ends = events.filter(|e| e.kind == "gate_tests_finished" || e.kind == "review_failed");
        let ends: Vec<_> = ends
            .map(|e| (e.kind.as_str(), e.commit.as_deref(), e.data.clone()))
            .collect();
        let tests = json!([{"name": "build", "exit": null}, {"name": "test", "exit": null}]);
        let want = [
            ("gate_tests_finished", Some("c1"), Some(json!({"tests": tests}))),
            (
                "review_failed",
                None,
                Some(json!({"reason": "the gate thread panicked"})),
            ),
        ];
        assert_eq!(ends, want);
        Ok(())
    }
}
