//! The plan with the center's cuts applied: a view of the plan from the journal (R-031).

use crate::centeranswer::Part;
use kapel_journal::{Event, Recorded};
use kapel_plan::{CutKind, PlanFile, Unit};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The plan as it stands after the project's recorded cuts, applied in journal order.
pub fn with_cuts(plan: &PlanFile, events: &[Recorded], project: &str) -> PlanFile {
    let mut view = plan.clone();
    for event in events.iter().map(Recorded::event) {
        if event.kind == "center_decision" && event.project == project {
            apply(&mut view.units, event);
        }
    }
    view
}

/// Puts the parts of one cut in the place of the cut unit; any other decision changes nothing.
fn apply(units: &mut Vec<Unit>, event: &Event) {
    let Some(data) = event.data.as_ref().filter(|d| d["outcome"] == "cut") else {
        return;
    };
    let ids: Option<Vec<String>> = field(data, "ids");
    let parts: Option<Vec<Part>> = field(data, "parts");
    let at = units.iter().position(|u| event.unit.as_ref() == Some(&u.id));
    let (Some(ids), Some(parts), Some(at)) = (ids, parts, at) else {
        return;
    };
    // The ids must be new to the plan, so that a cut can not be applied twice.
    let taken = |(i, id): (usize, &String)| ids[..i].contains(id) || units.iter().any(|u| u.id == *id);
    if ids.len() != parts.len() || ids.iter().enumerate().any(taken) {
        return;
    }
    let Some(last) = ids.last() else {
        return;
    };
    let old = units.remove(at);
    for dep in units.iter_mut().flat_map(|u| u.deps.iter_mut()) {
        if *dep == old.id {
            dep.clone_from(last);
        }
    }
    let mut deps = old.deps;
    let finer = ids.iter().zip(parts).enumerate().map(|(i, (id, part))| Unit {
        id: id.clone(),
        item: old.item.clone(),
        title: part.title,
        deps: std::mem::replace(&mut deps, vec![id.clone()]),
        files: part.files,
        size: part.size,
        check: part.check,
        what: part.what,
        cut: if i == 0 { CutKind::default() } else { CutKind::Chained },
        contract: None,
        size_limit: None,
        needs: part.needs,
    });
    units.splice(at..at, finer);
}

fn field<T: DeserializeOwned>(data: &Value, key: &str) -> Option<T> {
    T::deserialize(data.get(key)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn plan() -> R<PlanFile> {
        let unit =
            |id, deps| format!("[[unit]]\nid='{id}'\nitem='P'\ntitle='t'\ndeps={deps}\nfiles=[]\nsize=9\nwhat='w'\n");
        let text = format!(
            "wave=1\n{}{}{}",
            unit("A", "[]"),
            unit("B", "['A']"),
            unit("C", "['B','A']")
        );
        parse_plan(&text).map_err(|e| format!("{e:?}").into())
    }

    /// The view after cuts, each given as (project, cut unit, ids of its parts).
    fn viewed(name: &str, cuts: &[(&str, &str, &[&str])]) -> R<PlanFile> {
        let dir = TestDir::new("centerplan", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, unit, ids) in cuts {
            let part = |id: &&str| json!({"title": id, "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
            let parts: Vec<Value> = ids.iter().map(part).collect();
            let data = json!({"outcome": "cut", "ids": ids, "parts": parts});
            core.record(draft_in(project, "center_decision", Role::Center, Some(unit), data))?;
        }
        let events = core.events_after(0);
        let view = with_cuts(&plan()?, events, "kapel");
        assert_eq!(with_cuts(&view, events, "kapel"), view, "applying twice");
        Ok(view)
    }

    /// Each unit as "id:deps".
    fn shape(plan: &PlanFile) -> Vec<String> {
        plan.units
            .iter()
            .map(|u| format!("{}:{}", u.id, u.deps.join(",")))
            .collect()
    }

    #[test]
    fn no_events_another_project_and_unfit_cuts_leave_the_plan_equal() -> R {
        assert_eq!(viewed("none", &[])?, plan()?);
        let cuts: [(&str, &str, &[&str]); 5] = [
            ("other", "B", &["B1", "B2"]),
            ("kapel", "Z", &["Z1", "Z2"]),
            ("kapel", "B", &[]),
            ("kapel", "B", &["B1", "B1"]),
            ("kapel", "B", &["B1", "C"]),
        ];
        assert_eq!(viewed("skipped", &cuts)?, plan()?);
        Ok(())
    }

    #[test]
    fn a_cut_replaces_the_unit_by_a_chain_and_moves_its_dependents() -> R {
        let view = viewed("one", &[("kapel", "B", &["B1", "B2"])])?;
        assert_eq!(shape(&view), ["A:", "B1:A", "B2:B1", "C:B2,A"]);
        let made = &view.units[2];
        assert_eq!(
            (made.item.as_str(), made.title.as_str(), made.what.as_str()),
            ("P", "B2", "do")
        );
        assert_eq!(
            (made.files.join(","), made.size, made.check.as_str()),
            ("a.rs".to_string(), 5, "c")
        );
        assert_eq!((view.units[1].cut, made.cut), (CutKind::Vertical, CutKind::Chained));
        assert_eq!((&made.contract, made.size_limit), (&None, None));
        Ok(())
    }

    #[test]
    fn a_part_is_cut_again() -> R {
        let cuts: [(&str, &str, &[&str]); 2] = [("kapel", "A", &["A1", "A2"]), ("kapel", "A1", &["A3", "A4"])];
        let view = viewed("again", &cuts)?;
        assert_eq!(shape(&view), ["A3:", "A4:A3", "A2:A4", "B:A2", "C:B,A2"]);
        Ok(())
    }
}
