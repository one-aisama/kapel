//! Tells whether the owner answered a missing tool of a unit's gate, so the gate can run again (R-125).

use kapel_journal::Recorded;

/// Whether the owner answered a tool the unit's gate missed, and no gate was queued again since that answer.
/// Only the latest miss of each tool counts: a tool missed again after its answer waits for the next one.
pub fn answered(events: &[Recorded], project: &str, unit: &str) -> bool {
    let (mut answers, mut seen) = (Vec::new(), Vec::new());
    for event in events.iter().rev().map(Recorded::event) {
        let Some(data) = &event.data else { continue };
        let own = event.project == project && event.unit.as_deref() == Some(unit);
        // The answer is journaled Kapel-wide; its item id names the project.
        if event.kind == "inbox_item_answered" {
            answers.extend(data["item_id"].as_str());
        } else if own && event.kind == "gate_queued_again" {
            break;
        } else if own
            && event.kind == "gate_tool_missing"
            && let Some(tool) = data["tool"].as_str()
            && !seen.contains(&tool)
        {
            seen.push(tool);
            if answers.contains(&format!("tool/{project}/{tool}").as_str()) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recover::program_event;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_journal::KAPEL_WIDE;
    use serde_json::json;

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
}
