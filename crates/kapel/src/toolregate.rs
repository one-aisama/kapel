//! After the owner's answer on a missing tool of a unit's gate, the gate runs again on the same commit (R-125).

use std::path::Path;

use serde_json::{Value, json};

use kapel_core::core::Core;
use kapel_env::toolanswers::leaves_red;
use kapel_journal::{Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile};
use kapel_wire::active::{ActiveKind, record_active_started};
use kapel_wire::buildloop::LoopError;
use kapel_wire::runevents::{next_run_id, record_run_queued, record_run_started};
use kapel_wire::status::record_move_in;

use crate::recover::program_event;
use crate::retryplace::LOCAL_DEVICE;
use crate::reviewanswers;
use crate::reviews::Reviews;
use crate::unitdirs::base_of;

/// Gives the reviews each unit at the gate whose missing tool item was answered or withdrawn since, once for each;
/// an answer that leaves the unit red gives nothing.
/// The unit runs again under a new line, so its gate result settles it as any other.
pub(crate) fn queue_answered(core: &mut Core, project: &str, plan: &PlanFile, units: &Path, reviews: &mut Reviews) {
    let state = State::shared(core.events_after(0));
    for unit in plan.units.iter().map(|u| u.id.as_str()) {
        let events = core.events_after(0);
        if state.status_in(project, unit) != Some(UnitStatus::AtGate) {
            continue;
        }
        let Some(tool) = answered_tool(events, project, unit) else {
            continue;
        };
        let commit = (events.iter().rev().map(Recorded::event))
            .filter(|e| e.project == project && e.kind == "result_handed_in")
            .filter_map(|e| e.data.as_ref().filter(|d| d["unit"] == unit))
            .find_map(|d| d["commit"].as_str().map(str::to_owned));
        let (Some(commit), Some(base)) = (commit, base_of(units, unit)) else {
            continue;
        };
        let answers = reviewanswers::read(events, project, unit, &commit);
        // A unit settled at the gate has its answer; without one nothing here would ask a reviewer.
        if answers.0.is_none() {
            continue;
        }
        match open_line(core, project, unit, &tool) {
            Ok(()) => {
                reviews.handed_in(unit, &commit, &base);
                reviews.restore(unit, answers);
            }
            Err(error) => eprintln!("kapel: the gate of unit {unit} is not queued again: {error:?}"),
        }
    }
}

/// Notes why, makes the unit running and starts the line its gate result ends.
fn open_line(core: &mut Core, project: &str, unit: &str, tool: &str) -> Result<(), LoopError> {
    core.batch(|core| {
        let mut event = program_event(project, "gate_queued_again", Some(unit));
        event.data = Some(json!({"reason": format!("the owner answered the missing tool {tool}")}));
        core.record(event)?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(core, project, unit, UnitStatus::Running, Role::Program, &proof)?;
        let run = next_run_id(core.events_after(0));
        record_run_queued(core, project, run, unit)?;
        record_run_started(core, project, run, unit, LOCAL_DEVICE)?;
        let number = run.0.to_string();
        record_active_started(core, project, ActiveKind::Line, &number, Some(unit), "program")?;
        Ok(())
    })
}

/// Whether the item of a tool the unit's gate missed was answered or withdrawn, with no gate queued again since.
/// Only the latest miss of each tool counts: a tool missed again after its answer waits for the next one.
pub fn answered(events: &[Recorded], project: &str, unit: &str) -> bool {
    answered_tool(events, project, unit).is_some()
}

/// The tool of the latest answered item that `answered` finds.
fn answered_tool(events: &[Recorded], project: &str, unit: &str) -> Option<String> {
    let (mut answers, mut seen, mut installs, mut running) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for event in events.iter().rev().map(Recorded::event) {
        let Some(data) = &event.data else { continue };
        let own = event.project == project && event.unit.as_deref() == Some(unit);
        // An answer or withdrawal is found by its item id, which names the project.
        if matches!(event.kind.as_str(), "inbox_item_answered" | "inbox_item_withdrawn") {
            answers.extend(data["item_id"].as_str().filter(|_| !left_red(events, data)));
        } else if event.project == project
            && matches!(event.kind.as_str(), "tool_install_started" | "tool_install_ended")
            && let Some(tool) = data["tool"].as_str()
            && !installs.contains(&tool)
        {
            // The latest install event of the tool: a started one with no end after it is still running.
            installs.push(tool);
            if event.kind == "tool_install_started" {
                running.push(tool);
            }
        } else if own && event.kind == "gate_queued_again" {
            break;
        } else if own
            && event.kind == "gate_tool_missing"
            && let Some(tool) = data["tool"].as_str()
            && !seen.contains(&tool)
        {
            seen.push(tool);
            if answers.contains(&format!("tool/{project}/{tool}").as_str()) && !running.contains(&tool) {
                return Some(tool.to_owned());
            }
        }
    }
    None
}

/// Whether the answer is the one that only records the owner's word.
fn left_red(events: &[Recorded], answer: &Value) -> bool {
    let Some(choice) = answer["choice"].as_u64().and_then(|n| usize::try_from(n).ok()) else {
        return false;
    };
    let mut added = events.iter().rev().map(Recorded::event);
    let added = added.find_map(|e| {
        let data = e.data.as_ref()?;
        (e.kind == "inbox_item_added" && data["id"] == answer["item_id"]).then_some(data)
    });
    added.is_some_and(|item| {
        let text = |key: &str| item[key].as_str().unwrap_or_default();
        answer["item_id"].as_str().is_some_and(|id| id.starts_with("tool/"))
            && leaves_red(text("subject"), text("title"), choice)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reviews::ReviewCtx;
    use crate::testdir::TestDir;
    use kapel_device::card::Os;
    use kapel_gate::steps::Gate;
    use kapel_journal::KAPEL_WIDE;
    use kapel_journal::state::STATUS_KIND;
    use kapel_runs::local::GateRun;
    use kapel_wire::linestart::open_run;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn missed(core: &mut Core, project: &str, unit: &str, tool: &str) -> Outcome {
        let mut event = program_event(project, "gate_tool_missing", Some(unit));
        event.data = Some(json!({"tool": tool}));
        core.record(event)?;
        Ok(())
    }

    fn answer(core: &mut Core, item: &str) -> Outcome {
        let mut event = program_event(KAPEL_WIDE, "inbox_item_answered", None);
        event.data = Some(json!({"item_id": item}));
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn an_answer_counts_until_the_gate_is_queued_again() -> Outcome {
        let dir = TestDir::new("kapel-toolregate", "answer")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        missed(&mut core, "p", "U-1", "zip")?;
        missed(&mut core, "p", "U-1", "tar")?;
        assert!(!answered(core.events_after(0), "p", "U-1"));
        answer(&mut core, "tool/p/zip")?;
        assert!(answered(core.events_after(0), "p", "U-1"));
        core.record(program_event("p", "gate_queued_again", Some("U-1")))?;
        assert!(!answered(core.events_after(0), "p", "U-1"));
        missed(&mut core, "p", "U-1", "zip")?;
        assert!(!answered(core.events_after(0), "p", "U-1"));
        answer(&mut core, "tool/p/zip")?;
        assert!(answered(core.events_after(0), "p", "U-1"));
        // Missed again after the answer: that answer is spent.
        missed(&mut core, "p", "U-1", "zip")?;
        assert!(!answered(core.events_after(0), "p", "U-1"));
        Ok(())
    }

    #[test]
    fn leaving_the_unit_red_queues_no_gate() -> Outcome {
        for (choice, queued) in [(0, true), (1, false)] {
            let dir = TestDir::new("kapel-toolregate", "leave")?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            missed(&mut core, "p", "U-1", "zip")?;
            let mut item = program_event("p", "inbox_item_added", None);
            item.data = Some(json!({"id": "tool/p/zip", "subject": "zip", "title": "t"}));
            core.record(item)?;
            let mut event = program_event(KAPEL_WIDE, "inbox_item_answered", None);
            event.data = Some(json!({"item_id": "tool/p/zip", "choice": choice}));
            core.record(event)?;
            assert_eq!(answered(core.events_after(0), "p", "U-1"), queued, "{choice}");
        }
        Ok(())
    }

    #[test]
    fn another_project_or_unit_does_not_count() -> Outcome {
        let dir = TestDir::new("kapel-toolregate", "other")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        missed(&mut core, "p", "U-1", "zip")?;
        answer(&mut core, "tool/q/zip")?;
        assert!(!answered(core.events_after(0), "p", "U-1"));
        answer(&mut core, "tool/p/zip")?;
        assert!(!answered(core.events_after(0), "p", "U-2"));
        assert!(!answered(core.events_after(0), "q", "U-1"));
        // Their queueing again leaves the answer of this unit in place.
        core.record(program_event("p", "gate_queued_again", Some("U-2")))?;
        core.record(program_event("q", "gate_queued_again", Some("U-1")))?;
        assert!(answered(core.events_after(0), "p", "U-1"));
        Ok(())
    }

    fn install(core: &mut Core, kind: &str, ok: bool) -> Outcome {
        let mut event = program_event("p", kind, None);
        event.data = Some(json!({"tool": "zip", "ok": ok}));
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn an_answer_waits_for_the_install_to_end() -> Outcome {
        for ok in [true, false] {
            let dir = TestDir::new("kapel-toolregate", "install")?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            missed(&mut core, "p", "U-1", "zip")?;
            answer(&mut core, "tool/p/zip")?;
            assert!(answered(core.events_after(0), "p", "U-1"), "self-installed");
            install(&mut core, "tool_install_started", true)?;
            assert!(!answered(core.events_after(0), "p", "U-1"));
            install(&mut core, "tool_install_ended", ok)?;
            assert!(answered(core.events_after(0), "p", "U-1"));
        }
        Ok(())
    }

    #[test]
    fn a_withdrawn_item_counts_like_an_answer() -> Outcome {
        let dir = TestDir::new("kapel-toolregate", "withdrawn")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        missed(&mut core, "p", "U-1", "zip")?;
        let mut event = program_event("p", "inbox_item_withdrawn", None);
        event.data = Some(json!({"item_id": "tool/p/zip"}));
        core.record(event)?;
        assert!(answered(core.events_after(0), "p", "U-1"));
        Ok(())
    }

    fn write(core: &mut Core, kind: &str, data: Value) -> Outcome {
        let mut event = program_event("p", kind, Some("U-1"));
        event.data = Some(data);
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn after_the_answer_the_unit_gets_a_new_gate_run() -> Outcome {
        let dir = TestDir::new("kapel-toolregate", "again")?;
        std::fs::write(dir.join("U-1.base"), "b0")?;
        let unit = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";
        let plan = kapel_plan::parse_plan(&format!("wave = 1\n{unit}")).map_err(|e| format!("{e:?}"))?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        write(&mut core, "result_handed_in", json!({"unit": "U-1", "commit": "c1"}))?;
        reviewanswers::record(&mut core, "p", "U-1", "c1", "2", false, true, "fine");
        write(&mut core, "gate_tool_missing", json!({"tool": "zip"}))?;
        write(&mut core, STATUS_KIND, json!({"status": "at_gate"}))?;
        let mut reviews = Reviews::default();
        queue_answered(&mut core, "p", &plan, &dir.join(""), &mut reviews);
        assert!(open_run(core.events_after(0), "p", "U-1").is_none());
        answer(&mut core, "tool/p/zip")?;
        queue_answered(&mut core, "p", &plan, &dir.join(""), &mut reviews);
        assert!(open_run(core.events_after(0), "p", "U-1").is_some());
        let again = (core.events_after(0).iter().map(Recorded::event)).find(|e| e.kind == "gate_queued_again");
        let reason = again.and_then(|e| e.data.as_ref()).and_then(|d| d["reason"].as_str());
        assert!(
            reason.is_some_and(|r| r.contains("zip") && !r.contains("restarted")),
            "{reason:?}"
        );
        assert!(!reviews.waits_for_review("U-1"));
        let ctx = ReviewCtx {
            repo: &dir.join(""),
            project: "p",
            env_version: "1",
            system: Os::Linux,
        };
        let mut spawned = Vec::new();
        reviews.advance(&mut core, &ctx, &mut |_, unit, commit, _| {
            spawned.push(format!("{unit} {commit}"));
            std::thread::spawn(|| GateRun {
                gate: Gate { steps: Vec::new() },
                prepare_output: None,
                crashed: Vec::new(),
                limiter_busy: false,
                unstarted: Vec::new(),
                missing_tools: Vec::new(),
                missing_steps: Vec::new(),
            })
        });
        assert_eq!(spawned, ["U-1 c1"]);
        // The same answer queues nothing more, also when the unit is at the gate again.
        write(&mut core, STATUS_KIND, json!({"status": "at_gate"}))?;
        let before = core.events_after(0).len();
        queue_answered(&mut core, "p", &plan, &dir.join(""), &mut reviews);
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
