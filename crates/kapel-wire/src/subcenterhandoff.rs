//! What a sub-center starts with: the main center session it hangs under and its hand-over text (R-014, R-016).

use crate::buildloop::SubcenterAsk;
use crate::session::registry_of;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Recorded, State};
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_sessions::{Registry, SessionRecord, SessionState, created_event};

const RULES: &str = "## Common rules
- You only read and decide; the program carries your decisions out.
- You decide the cutting of your item and of over-size units.
- Everything else goes to the center.
- You have no shell: do not call Bash or PowerShell. You write no files.
- You may call Read, Glob, Grep, Task and Agent (your helpers), and Kapel's tools mcp__kapel__plan, \
mcp__kapel__task, mcp__kapel__code_map, mcp__kapel__file_skeleton, mcp__kapel__code_window and \
mcp__kapel__code_search.
- WebFetch and WebSearch wait for the owner's word.
- mcp__kapel__task gives only the task of this session, never another unit's: call it without a unit. \
The units of your scope are listed below.
- You were given no unit, so mcp__kapel__result is refused.
";

/// The number of the project's main center: its latest unended center with no starter, else the free number of a new one.
pub(crate) fn center_number(events: &[Recorded], project: &str) -> String {
    let registry = Registry::from_events(events);
    let created = events.iter().rev().map(Recorded::event);
    let open = created
        .filter(|e| e.kind == "session_created" && e.project == project)
        .filter_map(|e| registry.get(e.who.session.as_deref()?))
        .find(|entry| {
            let main = entry.record.role == Role::Center && entry.record.started_by.is_none();
            main && entry.project == project && !entry.state.is_some_and(SessionState::is_terminal)
        });
    if let Some(entry) = open {
        return entry.record.number.clone();
    }
    let base = format!("main-{project}");
    let mut number = base.clone();
    let mut suffix = 1_u64;
    while registry.get(&number).is_some() {
        suffix += 1;
        number = format!("{base}-{suffix}");
    }
    number
}

/// Records the standing main center that `sub` was started by, if the journal does not hold it yet; nothing is launched.
pub(crate) fn record_missing_center(core: &mut Core, project: &str, sub: &SessionRecord) -> Result<(), CoreError> {
    let number = center_number(core.events_after(0), project);
    if sub.started_by.as_ref() != Some(&number) || registry_of(core).get(&number).is_some() {
        return Ok(());
    }
    let center = SessionRecord {
        number,
        started_by: None,
        resumes: None,
        ..sub.clone()
    };
    let mut event = created_event(&center, project);
    event.who.role = Role::Program;
    let event = event.into_event(core.next_seq()?);
    core.append(event).map(drop)
}

/// The prompt of a sub-center: the common rules, its scope with the units and their statuses, its cap of lines.
pub(crate) fn handover(events: &[Recorded], project: &str, plan: &PlanFile, ask: &SubcenterAsk) -> String {
    let state = State::from_events(events);
    let mut text = format!("You are a sub-center of project {project}.\n\n{RULES}\n## Your scope\n");
    for id in &ask.items {
        let item = plan.items.iter().find(|item| &item.id == id);
        let title = item.map_or("not in the plan", |item| item.title.as_str());
        text.push_str(&format!("Item {id}: {title}\n"));
        for unit in plan.units.iter().filter(|unit| &unit.item == id) {
            let status = state.status_in(project, &unit.id);
            let status = status.map_or("no status", |status| status.label());
            text.push_str(&format!("- {} ({status}): {}\n", unit.id, unit.title));
        }
    }
    for area in &ask.areas {
        text.push_str(&format!("Area {area}\n"));
    }
    let cap = ask.line_cap;
    text.push_str(&format!(
        "\nCap of line runs: {cap}.\nThe program writes your final report from the journal.\n"
    ));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hand_over_says_what_a_sub_center_may_call() -> Result<(), kapel_plan::PlanError> {
        let plan = kapel_plan::parse_plan("wave = 1")?;
        let ask = SubcenterAsk {
            items: Vec::new(),
            areas: Vec::new(),
            worktree_roots: Vec::new(),
            line_cap: 1,
        };
        let text = handover(&[], "p", &plan, &ask);
        for part in [
            "You have no shell",
            "Read, Glob, Grep, Task and Agent",
            "mcp__kapel__plan, mcp__kapel__task, mcp__kapel__code_map",
            "mcp__kapel__file_skeleton, mcp__kapel__code_window and mcp__kapel__code_search",
            "WebFetch and WebSearch wait for the owner's word",
            "only the task of this session, never another unit's",
            "mcp__kapel__result is refused",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        Ok(())
    }
}
