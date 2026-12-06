//! A tool a gate run reported as missing is journaled and told to the owner once per project.

use kapel_core::core::{Core, CoreError};
use kapel_env::toolneed::install_note;
use kapel_journal::{Event, Recorded, Who};
use kapel_model::Role;
use kapel_wire::inbox::record_item;
use kapel_word::{InboxItem, InboxKind};
use serde_json::json;

const TOOL_MISSING: &str = "tool_missing";

/// Records each of `tools` not yet told for `project`: one event and one owner notification.
pub fn record_missing_tools(core: &mut Core, project: &str, tools: &[String]) {
    for tool in tools {
        let told = core.events_after(0).iter().map(Recorded::event).any(|event| {
            let named = event.data.as_ref().is_some_and(|data| data["tool"] == tool.as_str());
            event.kind == TOOL_MISSING && event.project == project && named
        });
        if told {
            continue;
        }
        if let Err(error) = tell(core, project, tool) {
            eprintln!("kapel: the missing tool {tool:?} is not recorded: {error}");
        }
    }
}

/// The event and the item are written together, so a told tool always has its item.
fn tell(core: &mut Core, project: &str, tool: &String) -> Result<(), CoreError> {
    let note = install_note(std::slice::from_ref(tool)).unwrap_or_default();
    let id = format!("tool/{project}/{tool}");
    let title = format!("A gate misses a tool, {note}");
    // The closed list of kinds (R-017) has the device as the nearest one for a missing tool.
    let item = InboxItem::new(&id, project, InboxKind::DeviceNeeded, &title, tool)
        .map_err(|e| CoreError::JournalFault(format!("{e:?}")))?;
    let event = Event {
        seq: 0,
        kind: TOOL_MISSING.to_owned(),
        project: project.to_owned(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: None,
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(json!({"tool": tool, "note": note})),
    };
    core.batch(|core| {
        core.record(event)?;
        record_item(core, &item)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_wire::inbox::waiting_from_events;

    #[test]
    fn two_runs_missing_the_same_tool_give_one_event_and_one_notification() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-toolmiss", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let tools = ["zip".to_owned()];
        record_missing_tools(&mut core, "p", &tools);
        record_missing_tools(&mut core, "p", &tools);
        let events = core.events_after(0).iter().map(Recorded::event);
        let told: Vec<_> = events.filter(|e| e.kind == TOOL_MISSING).collect();
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].data, Some(json!({"tool": "zip", "note": "install: zip"})));
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        Ok(())
    }
}
