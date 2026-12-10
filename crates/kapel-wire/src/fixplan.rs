//! The plan with the fix units of rolled-back units added: a view of the plan from the journal (R-079, R-041).

use crate::centerplan::with_cuts;
use crate::fullrun::red_steps_of_fix;
use crate::plan::plan_change_event;
use crate::planrebuild::Events;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_metrics::kind::PLAN_CHANGE;
use kapel_model::Role;
use kapel_plan::{PlanFile, Unit};

/// Each fix the journal of the project calls for, as (rolled-back unit, id of its fix), in journal order.
fn needed<'a>(events: impl Events<'a>, project: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let ours = events.into_iter().map(Recorded::event);
    let ours = ours.filter(move |e| e.kind == "fix_unit_needed" && e.project == project);
    ours.filter_map(|e| Some((e.unit.as_deref()?, e.data.as_ref()?["fix"].as_str()?)))
}

/// The plan with one unit per needed fix after its rolled-back unit; the center's cuts of a fix are applied.
pub fn with_fixes<'a>(plan: &PlanFile, events: impl Events<'a>, project: &'a str) -> PlanFile {
    let mut view = plan.clone();
    for (unit, fix) in needed(events.clone(), project) {
        // A fix that was cut is in the plan as its parts.
        let parts = format!("{fix}-");
        let placed = view.units.iter().any(|u| u.id == fix || u.id.starts_with(&parts));
        let Some(at) = view.units.iter().position(|u| u.id == unit) else {
            continue;
        };
        if placed {
            continue;
        }
        let old = view.units[at].clone();
        for dep in view.units.iter_mut().flat_map(|u| u.deps.iter_mut()) {
            if *dep == old.id {
                *dep = fix.to_string();
            }
        }
        let mut what = format!(
            "{} The change of {unit} was rolled back after a red full run: redo it without breaking that run.",
            old.what
        );
        let red = red_steps_of_fix(events.clone(), project, fix);
        for step in &red {
            what.push_str(&format!("\nRed step {}: {}", step.name, step.run));
        }
        if !red.is_empty() {
            what.push_str(
                "\nRun these red steps first and read their output before changing code (the full-run results keep exit codes only, no output). The fix must keep these steps green.",
            );
        }
        let title = format!("Fix: {}", old.title);
        let id = fix.to_string();
        view.units.insert(at + 1, Unit { id, title, what, ..old });
    }
    with_cuts(&view, events, project)
}

/// Records once, as the program, that each needed fix in the plan was added to it, its item as parent.
pub fn record_fixes(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), CoreError> {
    let events = core.events_after(0);
    let added = |fix: &str| {
        events
            .iter()
            .map(Recorded::event)
            .any(|e| e.kind == PLAN_CHANGE && e.project == project && e.unit.as_deref() == Some(fix))
    };
    let missing: Vec<_> = needed(events, project)
        .filter(|(_, fix)| !added(fix))
        .filter_map(|(_, fix)| plan.units.iter().find(|u| u.id == fix))
        .map(|u| plan_change_event(project, "added", &u.id, std::slice::from_ref(&u.item), Role::Program))
        .collect();
    for event in missing {
        core.record(event)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;
    use serde_json::{Value, json};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn plan() -> R<PlanFile> {
        let unit = |id, deps| {
            format!(
                "[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\ndeps={deps}\nfiles=['a.rs']\nsize=9\ncheck='c'\nwhat='w'\n"
            )
        };
        let text = format!(
            "wave=1\n{}{}{}",
            unit("A", "[]"),
            unit("B", "['A']"),
            unit("C", "['B']")
        );
        parse_plan(&text).map_err(|e| format!("{e:?}").into())
    }

    fn journal(name: &str, events: &[(&str, &str, &str, Value)]) -> R<(TestDir, Core)> {
        let dir = TestDir::new("fixplan", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, kind, unit, data) in events {
            core.record(draft_in(project, kind, Role::Program, Some(unit), data.clone()))?;
        }
        Ok((dir, core))
    }

    /// Each unit as "id:deps".
    fn shape(plan: &PlanFile) -> Vec<String> {
        plan.units
            .iter()
            .map(|u| format!("{}:{}", u.id, u.deps.join(",")))
            .collect()
    }

    fn needed_for<'a>(project: &'a str, unit: &'a str, fix: &str) -> (&'a str, &'a str, &'a str, Value) {
        (project, "fix_unit_needed", unit, json!({"fix": fix}))
    }

    #[test]
    fn the_project_events_of_the_index_give_the_same_plan_as_all_events() -> R {
        let events = [needed_for("other", "A", "A-fix"), needed_for("kapel", "B", "B-fix")];
        let (_dir, core) = journal("indexed", &events)?;
        let of_project = core.events_of("kapel");
        let view = with_fixes(&plan()?, of_project.iter().copied(), "kapel");
        assert_eq!(view, with_fixes(&plan()?, core.events_after(0), "kapel"));
        assert_ne!(view, plan()?);
        Ok(())
    }

    #[test]
    fn a_needed_fix_follows_its_unit_and_takes_over_its_dependents() -> R {
        let events = [needed_for("other", "A", "A-fix"), needed_for("kapel", "B", "B-fix")];
        let (_dir, mut core) = journal("added", &events)?;
        let view = with_fixes(&plan()?, core.events_after(0), "kapel");
        assert_eq!(shape(&view), ["A:", "B:A", "B-fix:A", "C:B-fix"]);
        let (old, fix) = (&view.units[1], &view.units[2]);
        assert_eq!(
            (&fix.item, &fix.files, &fix.check, fix.size),
            (&old.item, &old.files, &old.check, old.size)
        );
        assert_eq!(fix.title, "Fix: t");
        assert!(fix.what.starts_with("w ") && fix.what.contains("rolled back after a red full run"));
        assert_eq!(with_fixes(&view, core.events_after(0), "kapel"), view, "applying twice");
        let part = json!({"title": "p", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let cut = json!({"outcome": "cut", "ids": ["B-fix-1", "B-fix-2"], "parts": [part.clone(), part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("B-fix"), cut))?;
        let view = with_fixes(&plan()?, core.events_after(0), "kapel");
        assert_eq!(shape(&view), ["A:", "B:A", "B-fix-1:A", "B-fix-2:B-fix-1", "C:B-fix-2"]);
        assert_eq!(
            with_fixes(&view, core.events_after(0), "kapel"),
            view,
            "the cut fix twice"
        );
        Ok(())
    }

    #[test]
    fn a_fix_names_the_red_steps_of_its_rollback_and_without_steps_keeps_the_old_text() -> R {
        let steps = json!([{"name": "tests", "run": "cargo test"}]);
        let events = [
            ("kapel", "snapshot_red", "-", json!({"number": 1, "steps": steps})),
            ("kapel", "snapshot_red", "-", json!({"number": 2})),
            ("kapel", "unit_rolled_back", "B", json!({"snapshot": 1})),
            needed_for("kapel", "B", "B-fix"),
            ("kapel", "unit_rolled_back", "C", json!({"snapshot": 2})),
            needed_for("kapel", "C", "C-fix"),
        ];
        let (_dir, core) = journal("redsteps", &events)?;
        let view = with_fixes(&plan()?, core.events_after(0), "kapel");
        let what = |id: &str| view.units.iter().find(|u| u.id == id).map(|u| u.what.clone());
        let rolled = "w The change of B was rolled back after a red full run: redo it without breaking that run.";
        let with = format!(
            "{rolled}\nRed step tests: cargo test\nRun these red steps first and read their output before changing code (the full-run results keep exit codes only, no output). The fix must keep these steps green."
        );
        assert_eq!(what("B-fix"), Some(with));
        let old = "w The change of C was rolled back after a red full run: redo it without breaking that run.";
        assert_eq!(what("C-fix").as_deref(), Some(old));
        assert_eq!(with_fixes(&view, core.events_after(0), "kapel"), view, "applying twice");
        Ok(())
    }

    #[test]
    fn an_added_fix_is_recorded_once_as_a_plan_change() -> R {
        let (_dir, mut core) = journal("recorded", &[needed_for("kapel", "B", "B-fix")])?;
        let view = with_fixes(&plan()?, core.events_after(0), "kapel");
        record_fixes(&mut core, "kapel", &view)?;
        record_fixes(&mut core, "kapel", &view)?;
        let events = core.events_after(0).iter().map(Recorded::event);
        let changes: Vec<_> = events.filter(|e| e.kind == PLAN_CHANGE).collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].unit.as_deref(), Some("B-fix"));
        assert_eq!(
            changes[0].data,
            Some(json!({"change": "added", "item": "B-fix", "parent": ["P"]}))
        );
        Ok(())
    }
}
