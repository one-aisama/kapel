//! The center's composition of a safety net: the plan item of a held hot spot and its units (R-111, R-014).

use crate::base::draft_in;
use crate::centeranswer::{Part, check_cut};
use crate::centerapply::{ApplyError, check_folder, record_decision};
use crate::centercase::Case;
use crate::fixplan::with_fixes;
use crate::plan::record_plan_change;
use crate::safetynet::SAFETY_NET;
use crate::wave::wave_events;
use kapel_core::core::Core;
use kapel_journal::State;
use kapel_model::Role;
use kapel_plan::{PlanFile, WaveEventKind};
use serde_json::json;

/// Records the safety-net item of the case's spot in the running wave, its units and their plan changes, in one batch.
pub fn apply_safety_net(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    case: &Case,
    units: &[Part],
) -> Result<(), ApplyError> {
    check_cut(units, plan.settings.cut_target_lines).map_err(ApplyError::Refused)?;
    let folder = check_folder(core, project);
    for (n, unit) in units.iter().enumerate() {
        crate::checkcmd::startable_in(&unit.check, folder.as_deref())
            .map_err(|why| ApplyError::Refused(format!("part {n}: {why}")))?;
    }
    let path = case.unit.as_str();
    let mut parts = units.to_vec();
    for part in &mut parts {
        part.what = format!(
            "{} A test here must fail if the present behaviour of {path} changes.",
            part.what
        );
    }
    core.batch(|core| {
        let events = core.events_after(0);
        let view = with_fixes(plan, events, project);
        let state = State::from_events(events);
        let free = |id: &String| {
            !view.items.iter().any(|i| i.id == *id)
                && !view.units.iter().any(|u| u.id == *id)
                && state.status_in(project, id).is_none()
        };
        let mut items = (1..).map(|n: u32| format!("net-{n}")).filter(free);
        let item = items
            .next()
            .ok_or_else(|| ApplyError::Failed("no free item id".to_string()))?;
        let numbered = (1..).map(|n: u32| format!("{item}-{n}"));
        let ids: Vec<String> = numbered.filter(free).take(parts.len()).collect();
        let started = wave_events(events, project).rfind(|w| w.kind == WaveEventKind::Started);
        let wave = started.map_or(plan.wave, |w| w.wave);
        let title = format!("{SAFETY_NET} {path}");
        let held = events.iter().map(|r| r.event()).find(|e| e.seq == case.seq);
        let unit = held.and_then(|e| e.unit.as_deref());
        let unit = view.units.iter().find(|u| Some(u.id.as_str()) == unit);
        let of = unit.and_then(|u| view.items.iter().find(|i| i.id == u.item));
        let parent = of.map(|i| i.parent.clone());
        let parent = parent.ok_or_else(|| ApplyError::Failed("no plan item for the held unit".to_string()))?;
        let data = json!({"id": item, "title": title, "parent": parent, "wave": wave});
        let mut added = draft_in(project, "plan_item_added", Role::Center, None, data);
        added.who.session = Some(session.to_string());
        core.record(added)?;
        let data = json!({"outcome": "compose", "ids": ids, "parts": parts, "item": item});
        record_decision(core, project, session, case, data)?;
        let own = [item.clone()];
        let changes = std::iter::once((&item, &parent[..])).chain(ids.iter().map(|id| (id, &own[..])));
        for (id, parent) in changes {
            let changed = record_plan_change(core, project, "added", id, parent, Role::Center, &title, parent);
            changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centercase::{CaseKind, open_cases};
    use crate::centerreply::{Reply, handle_answer};
    use crate::safetyheld::SAFETY_NET_HELD;
    use crate::testdir::TestDir;
    use crate::wave::record_wave;
    use kapel_plan::{WaveEvent, parse_plan};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn a_compose_adds_the_item_and_its_units_and_a_rework_is_refused() -> R {
        let dir = TestDir::new("centersafety", "compose")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = "wave=1\n[[item]]\nid='P'\ntitle='p'\nparent=['R-7']\nwave=1\n\
            [[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=['a.rs']\nsize=9\ncheck='c'\nwhat='w'\n";
        let plan = parse_plan(text).map_err(|e| format!("{e:?}"))?;
        let started = WaveEvent {
            kind: WaveEventKind::Started,
            wave: 3,
        };
        record_wave(&mut core, "web", started, &[])?;
        let data = json!({"spot": "a.rs"});
        core.record(draft_in("web", SAFETY_NET_HELD, Role::Program, Some("U-1"), data))?;
        let case = open_cases(core.events_after(0), "web", &plan).pop().ok_or("no case")?;
        assert_eq!(case.kind, CaseKind::SafetyNet);
        let rework = "DECISION: rework\n{\"note\": \"again\"}";
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, false, false, rework);
        assert!(matches!(&got, Reply::Retry(m) if m.contains("a safety_net case accepts only compose")));
        let before = core.events_after(0).len();
        let text = r#"DECISION: compose
{"units":[{"title":"t","what":"w","files":["a.rs"],"size":1,"check":"cargo test"}]}"#;
        let got = handle_answer(&mut core, "web", &plan, "s-1", &case, true, false, text);
        assert_eq!(got, Reply::Done(Vec::new()));
        let requirements = ["R-7".to_string()];
        let seen = crate::planview::view(&plan, core.events_after(0), "web", &requirements);
        assert_eq!(seen.rejects, []);
        let view = seen.plan;
        let items: Vec<_> = view
            .items
            .iter()
            .skip(1)
            .map(|i| (i.id.as_str(), i.title.as_str(), i.wave))
            .collect();
        assert_eq!(items, [("net-1", "Safety net: a.rs", 3)]);
        let units: Vec<_> = view
            .units
            .iter()
            .skip(1)
            .map(|u| (u.id.as_str(), u.item.as_str(), u.what.as_str()))
            .collect();
        let what = "w A test here must fail if the present behaviour of a.rs changes.";
        assert_eq!(units, [("net-1-1", "net-1", what)]);
        assert_eq!(open_cases(core.events_after(0), "web", &plan), []);
        let new = core.events_after(0).iter().skip(before).map(|r| r.event());
        let new: Vec<_> = new.take(4).map(|e| (e.kind.as_str(), e.who.role)).collect();
        let kinds = ["plan_item_added", "center_decision", "plan_change", "plan_change"];
        assert_eq!(new, kinds.map(|kind| (kind, Role::Center)));
        Ok(())
    }
}
