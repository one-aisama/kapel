//! The end of a sub-center: which live ones ended and why, their reports and the reports not yet read (R-016).

use crate::active::{ActiveKind, active_in};
use crate::base::draft_in;
use crate::pick::statuses;
use crate::subcenterstart::live_scopes_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_model::{Role, UnitStatus};
use kapel_plan::PlanFile;
use kapel_sessions::Scope;
use serde_json::{Value, json};

/// Why a sub-center ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    ScopeDone,
    LineCap,
    /// Given by the caller that stops the sub-centers at the usage threshold (R-039).
    UsageStop,
}

impl EndReason {
    /// The reason as a report names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::ScopeDone => "scope_done",
            Self::LineCap => "line_cap",
            Self::UsageStop => "usage_stop",
        }
    }
}

/// The live sub-centers without a report whose scope is done or whose line cap is reached with no line active.
pub fn ended(core: &Core, project: &str, plan: &PlanFile) -> Vec<(String, EndReason)> {
    let events = core.events_of(project);
    let known = statuses(core, project);
    let active = active_in(events.iter().copied());
    let closed = |id: &str| {
        matches!(
            known.get(id),
            Some(UnitStatus::Done | UnitStatus::Merged | UnitStatus::Dropped)
        )
    };
    let reason = |scope: &Scope| {
        let mut units = plan.units.iter().filter(|u| scope.items.contains(&u.item)).peekable();
        if units.peek().is_some() && units.all(|u| closed(&u.id)) {
            return Some(EndReason::ScopeDone);
        }
        let busy = active
            .iter()
            .any(|a| a.kind == ActiveKind::Line && a.started_by == scope.owner);
        let cap = line_cap(events.iter().copied(), project, &scope.owner)?;
        (!busy && lines_started(events.iter().copied(), project, &scope.owner) >= cap).then_some(EndReason::LineCap)
    };
    let reported = reported(events.iter().copied(), project);
    let live = live_scopes_in(core, events.iter().copied(), project).into_iter();
    live.filter(|scope| !reported.contains(&scope.owner.as_str()))
        .filter_map(|scope| reason(&scope).map(|reason| (scope.owner, reason)))
        .collect()
}

/// Records in one batch the report of each named live sub-center that has none yet.
pub fn record_reports(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    ends: &[(String, EndReason)],
) -> Result<(), CoreError> {
    core.batch(|core| {
        for (owner, reason) in ends {
            let events = core.events_of(project);
            let live = live_scopes_in(core, events.iter().copied(), project);
            let Some(scope) = live.into_iter().find(|s| s.owner == *owner) else {
                continue;
            };
            if reported(events.iter().copied(), project).contains(&owner.as_str()) {
                continue;
            }
            let known = statuses(core, project);
            let units = |wanted: &[UnitStatus]| {
                let own = plan.units.iter().filter(|u| scope.items.contains(&u.item));
                let found = own.filter(|u| known.get(&u.id).is_some_and(|s| wanted.contains(s)));
                found.map(|u| u.id.as_str()).collect::<Vec<_>>()
            };
            let data = json!({
                "session": owner, "items": scope.items, "reason": reason.name(),
                "lines_started": lines_started(events.iter().copied(), project, owner),
                "units_done": units(&[UnitStatus::Done, UnitStatus::Merged]),
                "units_stuck_or_waiting": units(&[UnitStatus::Stuck, UnitStatus::WaitsSlot, UnitStatus::WaitsAnswer]),
            });
            core.record(draft_in(project, "subcenter_report", Role::Program, None, data))?;
        }
        Ok(())
    })
}

/// The project's reports that no later `center_report_read` names by its seq, in journal order.
pub fn unread_reports<'a>(events: &'a [Recorded], project: &str) -> Vec<&'a Event> {
    let mut unread: Vec<&Event> = Vec::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        if event.kind == "subcenter_report" {
            unread.push(event);
        } else if event.kind == "center_report_read" {
            let named = event.data.as_ref().and_then(|d| d.get("report")?.as_u64());
            unread.retain(|report| Some(report.seq) != named);
        }
    }
    unread
}

/// The sessions of the project's sub-centers that have a report.
pub(crate) fn reported<'a>(events: impl IntoIterator<Item = &'a Recorded>, project: &str) -> Vec<&'a str> {
    let all = events.into_iter().map(Recorded::event);
    all.filter(|e| e.kind == "subcenter_report" && e.project == project)
        .filter_map(|e| e.data.as_ref()?.get("session")?.as_str())
        .collect()
}

/// The data of the project's events of the kind whose `key` names the sub-center.
fn of<'a>(
    events: impl IntoIterator<Item = &'a Recorded>,
    project: &'a str,
    kind: &'a str,
    key: &'a str,
    owner: &'a str,
) -> impl Iterator<Item = &'a Value> {
    let all = events.into_iter().map(Recorded::event);
    all.filter(move |e| e.kind == kind && e.project == project)
        .filter_map(|e| e.data.as_ref())
        .filter(move |data| data.get(key).and_then(Value::as_str) == Some(owner))
}

fn line_cap<'a>(events: impl IntoIterator<Item = &'a Recorded>, project: &'a str, owner: &'a str) -> Option<u64> {
    let mut scopes = of(events, project, "subcenter_scope", "owner", owner);
    scopes.find_map(|data| data.get("line_cap")?.as_u64())
}

fn lines_started<'a>(events: impl IntoIterator<Item = &'a Recorded>, project: &'a str, owner: &'a str) -> u64 {
    let started = of(events, project, "active_started", "started_by", owner);
    started.filter(|data| data["kind"] == "line").map(|_| 1).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::active::{record_active_ended, record_active_started};
    use crate::pick::enlist;
    use crate::scopequeue::next_scope;
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_metrics::settings::Settings;
    use kapel_plan::{MoveProof, UsageReading, parse_plan};
    use serde_json::json;

    #[test]
    fn the_ends_of_one_project_do_not_see_the_lines_of_another() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("subcenterreport", "two")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan =
            parse_plan("wave = 1\n[[item]]\nid = \"P-1\"\ntitle = \"t\"\nwave = 1\n").map_err(|e| format!("{e:?}"))?;
        for project in ["p", "q"] {
            let data = json!({"owner": "C-1", "items": ["P-1"], "areas": [], "line_cap": 1});
            core.record(draft_in(project, "subcenter_scope", Role::Program, None, data))?;
        }
        record_active_started(&mut core, "q", ActiveKind::Line, "L1", Some("U-1"), "C-1")?;
        assert_eq!(ended(&core, "p", &plan), []);
        assert_eq!(ended(&core, "q", &plan), []);
        record_active_ended(&mut core, "q", ActiveKind::Line, "L1")?;
        assert_eq!(ended(&core, "p", &plan), []);
        assert_eq!(ended(&core, "q", &plan), [("C-1".to_string(), EndReason::LineCap)]);
        Ok(())
    }

    #[test]
    fn ended_subcenters_report_once_and_only_an_unfinished_item_is_offered_again()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("subcenterreport", "ends")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut text = String::from("wave = 1\n");
        for n in 1..=2 {
            text += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nwave = 1\n");
        }
        for (unit, item) in [("U-1", "P-1"), ("U-2", "P-2"), ("U-3", "P-1")] {
            text += &format!("[[unit]]\nid = \"{unit}\"\nitem = \"{item}\"\n");
            text += "title = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\n";
        }
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        enlist(&mut core, "p", &plan).map_err(|e| format!("{e:?}"))?;
        for (owner, item, cap) in [("C-1", "P-1", 1), ("C-2", "P-2", 5)] {
            let data = json!({"owner": owner, "items": [item], "areas": [], "line_cap": cap});
            core.record(draft_in("p", "subcenter_scope", Role::Program, None, data))?;
        }
        record_active_started(&mut core, "p", ActiveKind::Line, "L1", Some("U-1"), "C-1")?;
        assert_eq!(ended(&core, "p", &plan), []);
        record_active_ended(&mut core, "p", ActiveKind::Line, "L1")?;
        let move_unit = |core: &mut Core, unit: &str, to, who| {
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            record_move_in(core, "p", unit, to, who, &proof).map_err(|e| format!("{e:?}"))
        };
        move_unit(&mut core, "U-2", UnitStatus::Dropped, Role::Center)?;
        move_unit(&mut core, "U-3", UnitStatus::WaitsSlot, Role::Program)?;
        let ends = ended(&core, "p", &plan);
        let want = [
            ("C-1".to_string(), EndReason::LineCap),
            ("C-2".to_string(), EndReason::ScopeDone),
        ];
        assert_eq!(ends, want);
        let offered = |core: &Core| {
            let reading = UsageReading { percent: 10 };
            next_scope(core, "p", &plan, &Settings::default(), reading).map(|ask| ask.items)
        };
        assert_eq!(offered(&core), None);
        record_reports(&mut core, "p", &plan, &ends)?;
        assert_eq!(ended(&core, "p", &plan), []);
        assert_eq!(offered(&core), Some(vec!["P-1".into()]));
        let before = core.events_after(0).len();
        record_reports(&mut core, "p", &plan, &[("C-1".into(), EndReason::UsageStop)])?;
        assert_eq!(core.events_after(0).len(), before);
        let reports = unread_reports(core.events_after(0), "p");
        let first = reports.first().ok_or("no report")?;
        assert_eq!(first.who.role, Role::Program);
        let expected = json!({
            "session": "C-1", "items": ["P-1"], "reason": "line_cap",
            "lines_started": 1, "units_done": [], "units_stuck_or_waiting": ["U-3"],
        });
        assert_eq!(first.data, Some(expected));
        let read = json!({"report": first.seq});
        core.record(draft_in("p", "center_report_read", Role::Center, None, read))?;
        let left = unread_reports(core.events_after(0), "p");
        let sessions = left.iter().filter_map(|e| e.data.as_ref()?["session"].as_str());
        assert_eq!(sessions.collect::<Vec<_>>(), ["C-2"]);
        move_unit(&mut core, "U-1", UnitStatus::Dropped, Role::Center)?;
        move_unit(&mut core, "U-3", UnitStatus::Dropped, Role::Center)?;
        assert_eq!(offered(&core), None);
        Ok(())
    }
}
