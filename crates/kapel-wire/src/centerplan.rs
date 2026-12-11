//! The plan with the center's cuts and the journalled items and edit units: a view from the journal (R-031, R-051).

use crate::centeranswer::Part;
use crate::owneritems::with_items;
use crate::planrebuild::Events;
use kapel_journal::{Event, Recorded};
use kapel_plan::{ChangeKind, CutKind, Item, PlanFile, Unit};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The plan as it stands after the project's recorded cuts, composes, waits, added items and edit units, applied in
/// journal order, with the owner items of the plan changes appended.
pub fn with_cuts<'a>(plan: &PlanFile, events: impl Events<'a>, project: &'a str) -> PlanFile {
    let mut view = plan.clone();
    // The wave that ran when an item was added; the plan's own wave before any wave started.
    let mut running = plan.wave;
    for event in events
        .clone()
        .into_iter()
        .map(Recorded::event)
        .filter(|e| e.project == project)
    {
        match event.kind.as_str() {
            "wave_started" => running = event.data.as_ref().and_then(|d| field(d, "wave")).unwrap_or(running),
            "center_decision" if event.data.as_ref().is_some_and(|d| d["outcome"] == "wait") => {
                add_wait(&mut view.units, events.clone(), event);
            }
            "center_decision" if event.data.as_ref().is_some_and(|d| d["outcome"] == "undepend") => {
                remove_deps(&mut view.units, event);
            }
            "center_decision" => apply(&mut view.units, event),
            "plan_item_added" => add_item(&mut view, event, running.saturating_add(1)),
            "edit_unit_added" => add_unit(&mut view.units, event),
            _ => {}
        }
    }
    with_items(&view, events, project)
}

/// Adds a journalled item whose id is new to the plan, in the wave it names or else in `next`, to wait
/// there until it is composed.
fn add_item(plan: &mut PlanFile, event: &Event, next: u32) {
    let Some(data) = event.data.as_ref() else {
        return;
    };
    let (Some(id), Some(title)) = (field::<String>(data, "id"), field(data, "title")) else {
        return;
    };
    if plan.items.iter().any(|i| i.id == id) {
        return;
    }
    plan.items.push(Item {
        id,
        title,
        parent: field(data, "parent").unwrap_or_default(),
        wave: field(data, "wave").unwrap_or(next),
        unclear: false,
        view: false,
    });
}

/// Adds the unit of a small edit once: vertical, after its origin unit only (R-051).
fn add_unit(units: &mut Vec<Unit>, event: &Event) {
    let data = event.data.clone().map(serde_json::from_value::<Unit>);
    let Some(Ok(unit)) = data else {
        return;
    };
    // A unit that was cut is in the plan as its parts, whose ids start with its own.
    let parts = format!("{}-", unit.id);
    if units.iter().any(|u| u.id == unit.id || u.id.starts_with(&parts)) {
        return;
    }
    units.push(Unit {
        deps: origin(&unit.id).into_iter().collect(),
        cut: CutKind::Vertical,
        ..unit
    });
}

/// The id before the last `-F<number>` of an edit unit id; none for an id without that form.
fn origin(id: &str) -> Option<String> {
    let (origin, number) = id.rsplit_once("-F")?;
    let numbered = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    numbered.then(|| origin.to_string())
}

/// Puts the parts of one cut in the place of the cut unit, or the composed units of an item at the end;
/// any other decision changes nothing.
fn apply(units: &mut Vec<Unit>, event: &Event) {
    let Some(data) = event.data.as_ref() else {
        return;
    };
    let compose = data["outcome"] == "compose";
    if !compose && data["outcome"] != "cut" {
        return;
    }
    let ids: Option<Vec<String>> = field(data, "ids");
    let parts: Option<Vec<Part>> = field(data, "parts");
    // A compose may name the item of its units; a cut always replaces the event's unit.
    let named: Option<String> = field(data, "item").filter(|_| compose);
    let (Some(ids), Some(parts), Some(subject)) = (ids, parts, named.as_ref().or(event.unit.as_ref())) else {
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
    if compose {
        let at = units.len();
        let named = parts.iter().filter_map(|p| p.kind);
        let strongest = units
            .iter()
            .filter(|u| u.item == *subject)
            .filter_map(|u| u.kind)
            .chain(named)
            .max_by_key(strength);
        let mut made = chain(subject, Vec::new(), &ids, parts, &[]);
        // The strongest kind counts once among the units made here; the others of them are fixes (R-151).
        let mut carried: Vec<ChangeKind> = made.iter().filter_map(|u| u.kind).collect();
        for unit in made.iter_mut().filter(|u| u.kind.is_none()) {
            unit.kind = strongest.map(|s| if carried.contains(&s) { ChangeKind::Fix } else { s });
            carried.extend(unit.kind);
        }
        units.splice(at.., made);
        return;
    }
    let Some(at) = units.iter().position(|u| u.id == *subject) else {
        return;
    };
    let old = units.remove(at);
    for dep in units.iter_mut().flat_map(|u| u.deps.iter_mut()) {
        if *dep == old.id {
            dep.clone_from(last);
        }
    }
    let mut made = chain(&old.item, old.deps, &ids, parts, &old.requirements);
    // The kind and the line of the cut unit count once, when its last part is done (R-151).
    for unit in &mut made {
        unit.kind = old.kind.map(|_| ChangeKind::Fix);
    }
    if let Some(end) = made.last_mut() {
        end.kind = old.kind;
        if end.change.is_none() {
            end.change = old.change;
            end.change_group = old.change_group;
        }
    }
    units.splice(at..at, made);
}

/// Adds to the waiting unit the dependencies of its wait that are in the plan (R-031). A rolled-back unit
/// whose fix is already placed is followed to it, as the fixes redirect the other dependencies (R-079).
fn add_wait<'a>(units: &mut [Unit], events: impl Events<'a>, event: &Event) {
    let after: Option<Vec<String>> = event.data.as_ref().and_then(|d| field(d, "after"));
    let mut deps = Vec::new();
    for mut dep in after.unwrap_or_default() {
        while let Some(fix) = placed_fix(units, events.clone(), &event.project, &dep) {
            dep = fix;
        }
        if units.iter().any(|u| u.id == dep) {
            deps.push(dep);
        }
    }
    if let Some(unit) = units.iter_mut().find(|u| Some(&u.id) == event.unit.as_ref()) {
        for dep in deps {
            if dep != unit.id && !unit.deps.contains(&dep) {
                unit.deps.push(dep);
            }
        }
    }
}

/// Removes from the unit of an undepend decision the dependencies it names (R-031).
fn remove_deps(units: &mut [Unit], event: &Event) {
    let deps: Option<Vec<String>> = event.data.as_ref().and_then(|d| field(d, "deps"));
    let unit = units.iter_mut().find(|u| Some(&u.id) == event.unit.as_ref());
    if let (Some(unit), Some(deps)) = (unit, deps) {
        unit.deps.retain(|dep| !deps.contains(dep));
    }
}

/// The unit that stands for the fix of `unit` in the plan: the fix, or the last of its parts when it was cut.
fn placed_fix<'a>(units: &[Unit], events: impl Events<'a>, project: &str, unit: &str) -> Option<String> {
    let mut ours = events.into_iter().map(Recorded::event).filter(|e| e.project == project);
    let needed = ours.find(|e| e.kind == "fix_unit_needed" && e.unit.as_deref() == Some(unit))?;
    let fix: String = field(needed.data.as_ref()?, "fix")?;
    let parts = format!("{fix}-");
    let whole = units.iter().find(|u| u.id == fix);
    let found = whole.or_else(|| units.iter().rfind(|u| u.id.starts_with(&parts)));
    found.map(|u| u.id.clone())
}

/// The order of the kinds of change: breaking above feature above fix (R-151).
fn strength(kind: &ChangeKind) -> u8 {
    match kind {
        ChangeKind::Fix => 0,
        ChangeKind::Feature => 1,
        ChangeKind::Breaking => 2,
    }
}

/// The units of the parts, each after the one before it; the first has `deps`. A part without a list of
/// requirements takes `inherited` (R-149).
fn chain(item: &str, mut deps: Vec<String>, ids: &[String], parts: Vec<Part>, inherited: &[String]) -> Vec<Unit> {
    let units = ids.iter().zip(parts).enumerate().map(|(i, (id, part))| Unit {
        id: id.clone(),
        item: item.to_string(),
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
        kind: part.kind,
        change: part.change,
        change_group: part.change_group,
        requirements: part.requirements.unwrap_or_else(|| inherited.to_vec()),
    });
    units.collect()
}

fn field<T: DeserializeOwned>(data: &Value, key: &str) -> Option<T> {
    T::deserialize(data.get(key)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::buildloop::tests::{PLAN, StandIn};
    use crate::buildloop::{Signal, StepOutcome, step};
    use crate::centergap::{Gap, record_gaps};
    use crate::editfork::{Mark, apply_mark};
    use crate::findings::record_findings;
    use crate::fixplan::with_fixes;
    use crate::giveout::GiveOutInputs;
    use crate::pick::{LoopContext, statuses};
    use crate::planview;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_merge::growth::{Kind, Rule, next};
    use kapel_merge::version::Version;
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{ChangeGroup, UsageReading, parse_plan};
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
    fn the_project_events_of_the_index_give_the_same_plan_as_all_events() -> R {
        let dir = TestDir::new("centerplan", "indexed")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for (project, ids) in [("other", ["O1", "O2"]), ("kapel", ["B1", "B2"])] {
            let part = |id: &&str| json!({"title": id, "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
            let data = json!({"outcome": "cut", "ids": ids, "parts": ids.iter().map(part).collect::<Vec<_>>()});
            core.record(draft_in(project, "center_decision", Role::Center, Some("B"), data))?;
        }
        let of_project = core.events_of("kapel");
        let view = with_cuts(&plan()?, of_project.iter().copied(), "kapel");
        assert_eq!(view, with_cuts(&plan()?, core.events_after(0), "kapel"));
        assert_eq!(shape(&view), ["A:", "B1:A", "B2:B1", "C:B2,A"]);
        Ok(())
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
    fn a_part_carries_its_requirements_and_else_takes_those_of_the_cut_unit() -> R {
        let dir = TestDir::new("centerplan", "reqs")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let own = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "requirements": ["R-2"]});
        let cut = json!({"outcome": "cut", "ids": ["B1", "B2"], "parts": [own, part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("B"), cut))?;
        let mut base = plan()?;
        base.units[1].requirements = vec!["R-1".to_string()];
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let got: Vec<_> = view.units[1..3].iter().map(|u| u.requirements.clone()).collect();
        assert_eq!(got, [["R-2"], ["R-1"]]);
        base.units[1].requirements.clear();
        let view = with_cuts(&base, core.events_after(0), "kapel");
        assert!(view.units[2].requirements.is_empty());
        Ok(())
    }

    #[test]
    fn only_the_last_part_keeps_the_kind_and_the_change_line() -> R {
        let dir = TestDir::new("centerplan", "kind")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        for (unit, ids) in [("B", ["B1", "B2"]), ("B2", ["B3", "B4"])] {
            let data = json!({"outcome": "cut", "ids": ids, "parts": [part, part]});
            core.record(draft_in("kapel", "center_decision", Role::Center, Some(unit), data))?;
        }
        let mut base = plan()?;
        base.units[1].kind = Some(ChangeKind::Breaking);
        base.units[1].change = Some("Dropped x".to_string());
        base.units[1].change_group = Some(ChangeGroup::Removed);
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let got: Vec<_> = view.units[1..4]
            .iter()
            .map(|u| (u.id.as_str(), u.kind, u.change.as_deref(), u.change_group))
            .collect();
        let (fix, breaking) = (Some(ChangeKind::Fix), Some(ChangeKind::Breaking));
        assert_eq!(
            got,
            [
                ("B1", fix, None, None),
                ("B3", fix, None, None),
                ("B4", breaking, Some("Dropped x"), Some(ChangeGroup::Removed)),
            ]
        );
        Ok(())
    }

    #[test]
    fn a_cut_keeps_the_old_line_on_the_last_part_unless_it_gives_its_own() -> R {
        let dir = TestDir::new("centerplan", "ownline")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let own = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c", "change": "Own"});
        for (unit, ids, last) in [("B", ["B1", "B2"], &part), ("C", ["C1", "C2"], &own)] {
            let data = json!({"outcome": "cut", "ids": ids, "parts": [part, last]});
            core.record(draft_in("kapel", "center_decision", Role::Center, Some(unit), data))?;
        }
        let mut base = plan()?;
        for unit in &mut base.units[1..] {
            unit.change = Some("Old".to_string());
            unit.change_group = Some(ChangeGroup::Fixed);
        }
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let got: Vec<_> = view
            .units
            .iter()
            .map(|u| (u.id.as_str(), u.change.as_deref(), u.change_group))
            .collect();
        let old = (Some("Old"), Some(ChangeGroup::Fixed));
        assert_eq!(got[2], ("B2", old.0, old.1));
        assert_eq!(got[4], ("C2", Some("Own"), None));
        Ok(())
    }

    #[test]
    fn a_compose_with_a_change_line_gives_a_unit_with_the_line_and_group() -> R {
        let dir = TestDir::new("centerplan", "composeline")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c",
            "change": "Added x", "change_group": "added"});
        let data = json!({"outcome": "compose", "item": "Q", "ids": ["Q-1"], "parts": [part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("A"), data))?;
        let view = with_cuts(&plan()?, core.events_after(0), "kapel");
        let unit = view.units.last().ok_or("no unit")?;
        assert_eq!(
            (unit.change.as_deref(), unit.change_group),
            (Some("Added x"), Some(ChangeGroup::Added))
        );
        Ok(())
    }

    #[test]
    fn composed_units_follow_under_their_item_once_and_can_be_cut() -> R {
        let dir = TestDir::new("centerplan", "compose")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        for (outcome, subject, ids) in [("compose", "Q", ["Q-1", "Q-2"]), ("cut", "Q-1", ["X", "Y"])] {
            let data = json!({"outcome": outcome, "ids": ids, "parts": [part, part]});
            core.record(draft_in("kapel", "center_decision", Role::Center, Some(subject), data))?;
        }
        let view = with_cuts(&plan()?, core.events_after(0), "kapel");
        assert_eq!(shape(&view), ["A:", "B:A", "C:B,A", "X:", "Y:X", "Q-2:Y"]);
        assert!(view.units[3..].iter().all(|u| u.item == "Q"));
        assert_eq!(with_cuts(&view, core.events_after(0), "kapel"), view, "applying twice");
        assert_eq!(with_cuts(&plan()?, core.events_after(0), "other"), plan()?);
        Ok(())
    }

    #[test]
    fn a_composed_unit_takes_its_own_kind_or_the_strongest_of_its_item() -> R {
        let dir = TestDir::new("centerplan", "composekind")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let named =
            |kind| json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c", "kind": kind});
        let mut base = plan()?;
        base.units[0].kind = Some(ChangeKind::Feature);
        base.units[1].kind = Some(ChangeKind::Breaking);
        let composes = [
            ("P", ["P-1", "P-2"], [part.clone(), named("fix")]),
            ("Q", ["Q-1", "Q-2"], [part.clone(), named("fix")]),
            ("R", ["R-1", "R-2"], [named("breaking"), part.clone()]),
            ("S", ["S-1", "S-2"], [part.clone(), part]),
        ];
        for (item, ids, parts) in composes {
            let data = json!({"outcome": "compose", "item": item, "ids": ids, "parts": parts});
            core.record(draft_in("kapel", "center_decision", Role::Center, Some("A"), data))?;
        }
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let kinds: Vec<_> = view.units[3..].iter().map(|u| u.kind).collect();
        let (fix, breaking) = (Some(ChangeKind::Fix), Some(ChangeKind::Breaking));
        assert_eq!(kinds, [breaking, fix, fix, fix, breaking, fix, None, None]);
        Ok(())
    }

    #[test]
    fn a_breaking_unit_cut_in_three_gives_fix_fix_breaking() -> R {
        let dir = TestDir::new("centerplan", "threeparts")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let data = json!({"outcome": "cut", "ids": ["B1", "B2", "B3"], "parts": [part, part, part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("B"), data))?;
        let mut base = plan()?;
        base.units[1].kind = Some(ChangeKind::Breaking);
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let kinds: Vec<_> = view.units[1..4].iter().map(|u| u.kind).collect();
        let (fix, breaking) = (Some(ChangeKind::Fix), Some(ChangeKind::Breaking));
        assert_eq!(kinds, [fix, fix, breaking]);
        // One snapshot per part after 0.21.0 grows 0.21.1, 0.21.2, 1.0.0.
        let mut version = Version {
            major: 0,
            minor: 21,
            patch: 0,
        };
        let grown: Vec<_> = [Kind::Fix, Kind::Fix, Kind::Breaking]
            .iter()
            .map(|kind| {
                version = next(version, Rule::ByKind, &[*kind]);
                version.to_string()
            })
            .collect();
        assert_eq!(grown, ["0.21.1", "0.21.2", "1.0.0"]);
        Ok(())
    }

    #[test]
    fn a_compose_without_kinds_gives_the_strongest_kind_once() -> R {
        let dir = TestDir::new("centerplan", "composeonce")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let data =
            json!({"outcome": "compose", "item": "P", "ids": ["P-1", "P-2", "P-3"], "parts": [part, part, part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("A"), data))?;
        let mut base = plan()?;
        base.units[1].kind = Some(ChangeKind::Feature);
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let kinds: Vec<_> = view.units[3..].iter().map(|u| u.kind).collect();
        let (fix, feature) = (Some(ChangeKind::Fix), Some(ChangeKind::Feature));
        assert_eq!(kinds, [feature, fix, fix]);
        Ok(())
    }

    #[test]
    fn a_part_is_cut_again() -> R {
        let cuts: [(&str, &str, &[&str]); 2] = [("kapel", "A", &["A1", "A2"]), ("kapel", "A1", &["A3", "A4"])];
        let view = viewed("again", &cuts)?;
        assert_eq!(shape(&view), ["A3:", "A4:A3", "A2:A4", "B:A2", "C:B,A2"]);
        Ok(())
    }

    #[test]
    fn a_journalled_item_waits_in_the_next_wave_once_and_replays_equal() -> R {
        let dir = TestDir::new("centerplan", "items")?;
        let path = dir.join("j.jsonl");
        let mut core = Core::open(&path)?;
        let gap = |title: &str| Gap {
            title: title.to_string(),
            rule: "R-014".to_string(),
        };
        record_gaps(&mut core, "other", "s-1", &[gap("theirs")]).map_err(|e| format!("{e:?}"))?;
        record_gaps(&mut core, "kapel", "s-1", &[gap("ours")]).map_err(|e| format!("{e:?}"))?;
        let added = core.events_after(0).iter().map(Recorded::event);
        let ours = added.filter(|e| e.kind == "plan_item_added" && e.project == "kapel");
        let data = ours.filter_map(|e| e.data.clone()).next().ok_or("no item")?;
        let id: String = field(&data, "id").ok_or("no id")?;
        let in_file = json!({"id": "P", "title": "again", "parent": ["R-031"]});
        for data in [data, in_file, json!({"title": "no id"})] {
            core.record(draft_in("kapel", "plan_item_added", Role::Center, None, data))?;
        }
        let mut base = plan()?;
        base.items.push(Item {
            id: "P".to_string(),
            title: "t".to_string(),
            parent: vec!["R-031".to_string()],
            wave: 1,
            unclear: false,
            view: false,
        });
        let view = with_cuts(&base, core.events_after(0), "kapel");
        let made = Item {
            id,
            title: "ours".to_string(),
            parent: vec!["R-014".to_string()],
            wave: 2,
            unclear: false,
            view: false,
        };
        assert_eq!(view.items, [base.items[0].clone(), made]);
        assert_eq!(view.units, base.units);
        assert_eq!(with_fixes(&base, core.events_after(0), "kapel"), view);
        assert_eq!(with_cuts(&view, core.events_after(0), "kapel"), view, "applying twice");
        drop(core);
        let replayed = Core::open(&path)?;
        assert_eq!(with_cuts(&base, replayed.events_after(0), "kapel"), view);
        Ok(())
    }

    #[test]
    fn a_record_that_names_the_wave_or_the_item_keeps_it() -> R {
        let dir = TestDir::new("centerplan", "named")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for data in [
            json!({"id": "N", "title": "named", "wave": 7}),
            json!({"id": "M", "title": "next"}),
        ] {
            core.record(draft_in("kapel", "plan_item_added", Role::Center, None, data))?;
        }
        let part = json!({"title": "t", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        for (id, item) in [("X", Some("N")), ("Y", None)] {
            let mut data = json!({"outcome": "compose", "ids": [id], "parts": [part]});
            if let Some(item) = item {
                data["item"] = json!(item);
            }
            core.record(draft_in("kapel", "center_decision", Role::Center, Some("Q"), data))?;
        }
        let view = with_cuts(&plan()?, core.events_after(0), "kapel");
        let waves: Vec<_> = view.items.iter().map(|i| (i.id.as_str(), i.wave)).collect();
        assert_eq!(waves, [("N", 7), ("M", 2)]);
        let items: Vec<_> = view.units[3..]
            .iter()
            .map(|u| (u.id.as_str(), u.item.as_str()))
            .collect();
        assert_eq!(items, [("X", "N"), ("Y", "Q")]);
        Ok(())
    }

    #[test]
    fn a_wait_adds_dependencies_that_follow_a_rolled_back_unit_to_its_fix() -> R {
        let dir = TestDir::new("centerplan", "wait")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut base = plan()?;
        base.units[2].deps = Vec::new();
        let wait = json!({"outcome": "wait", "after": ["B", "Z", "C", "B"]});
        core.record(draft_in(
            "kapel",
            "center_decision",
            Role::Center,
            Some("C"),
            wait.clone(),
        ))?;
        let view = with_cuts(&base, core.events_after(0), "kapel");
        assert_eq!(shape(&view), ["A:", "B:A", "C:B"]);
        assert_eq!(with_cuts(&view, core.events_after(0), "kapel"), view, "applying twice");
        assert_eq!(with_cuts(&base, core.events_after(0), "other"), base);

        let fix = json!({"fix": "B-fix"});
        core.record(draft_in("kapel", "fix_unit_needed", Role::Program, Some("B"), fix))?;
        let fixed = ["A:", "B:A", "B-fix:A", "C:B-fix"];
        assert_eq!(shape(&with_fixes(&view, core.events_after(0), "kapel")), fixed);
        assert_eq!(shape(&with_fixes(&base, core.events_after(0), "kapel")), fixed);

        let part = json!({"title": "p", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let cut = json!({"outcome": "cut", "ids": ["B-fix-1", "B-fix-2"], "parts": [part.clone(), part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("B-fix"), cut))?;
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("C"), wait))?;
        let cut_fix = ["A:", "B:A", "B-fix-1:A", "B-fix-2:B-fix-1", "C:B-fix-2"];
        let view = with_fixes(&view, core.events_after(0), "kapel");
        assert_eq!(shape(&view), cut_fix);
        assert_eq!(shape(&with_fixes(&base, core.events_after(0), "kapel")), cut_fix);
        assert_eq!(with_fixes(&view, core.events_after(0), "kapel"), view, "applying twice");
        Ok(())
    }

    #[test]
    fn an_undepend_takes_the_dependency_out_of_the_first_part_of_a_later_cut() -> R {
        let dir = TestDir::new("centerplan", "undepend")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let undepend = json!({"outcome": "undepend", "deps": ["A"]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("C"), undepend))?;
        let part = json!({"title": "p", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let cut = json!({"outcome": "cut", "ids": ["C1", "C2"], "parts": [part.clone(), part]});
        core.record(draft_in("kapel", "center_decision", Role::Center, Some("C"), cut))?;
        let events = core.events_after(0);
        let view = with_cuts(&plan()?, events, "kapel");
        assert_eq!(shape(&view), ["A:", "B:A", "C1:B", "C2:C1"]);
        assert_eq!(
            shape(&with_cuts(&view, events, "kapel")),
            shape(&view),
            "applying twice"
        );
        Ok(())
    }

    /// One `Next` step of the build loop on the view of the plan from the journal.
    fn next_on_view(core: &mut Core, base: &PlanFile) -> R<Vec<StepOutcome>> {
        let requirements = ["R-1".to_string()];
        let view = planview::view(base, core.events_after(0), "demo", &requirements);
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: view.linked,
        };
        let ctx = LoopContext {
            plan: &view.plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        step(core, &ctx, &mut StandIn(None), reading, Signal::Next).map_err(|e| format!("{e:?}").into())
    }

    #[test]
    fn a_small_edit_unit_is_in_the_view_once_and_is_given_out() -> R {
        let dir = TestDir::new("centerplan", "edit")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let base = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        next_on_view(&mut core, &base)?;
        record_findings(&mut core, "demo", "U-1", "abc", "FINDING: b.rs | 9 | fix | test")?;
        let mark = Mark {
            small: true,
            title: "edit".into(),
            what: "fix".into(),
            // Not a file of U-1, which is running and holds its files (R-038).
            files: vec!["b.rs".into()],
            size: 9,
            check: "cargo test".into(),
        };
        apply_mark(&mut core, "demo", "s-1", &base, "U-1-F1", &mark).map_err(|e| format!("{e:?}"))?;
        let view = with_cuts(&base, core.events_after(0), "demo");
        assert_eq!(shape(&view), ["U-1:", "U-1-F1:U-1"]);
        assert_eq!(view.units[..1], base.units[..]);
        let made = &view.units[1];
        assert_eq!(
            (made.item.as_str(), made.what.as_str(), made.cut),
            ("P-1", "fix", CutKind::Vertical)
        );
        assert_eq!(with_cuts(&view, core.events_after(0), "demo"), view, "applying twice");
        assert_eq!(with_cuts(&base, core.events_after(0), "other"), base);
        // It waits until its origin is done.
        next_on_view(&mut core, &base)?;
        assert_ne!(statuses(&core, "demo").get("U-1-F1"), Some(&UnitStatus::Running));
        let done = json!({"status": "done"});
        core.record(draft_in("demo", "status", Role::Program, Some("U-1"), done))?;
        let outcomes = next_on_view(&mut core, &base)?;
        assert!(matches!(&outcomes[..], [StepOutcome::Started { .. }]), "{outcomes:?}");
        assert_eq!(statuses(&core, "demo").get("U-1-F1"), Some(&UnitStatus::Running));
        let part = json!({"title": "p", "what": "do", "files": ["a.rs"], "size": 5, "check": "c"});
        let cut = json!({"outcome": "cut", "ids": ["U-1-F1-1", "U-1-F1-2"], "parts": [part.clone(), part]});
        core.record(draft_in("demo", "center_decision", Role::Center, Some("U-1-F1"), cut))?;
        let view = with_cuts(&base, core.events_after(0), "demo");
        assert_eq!(shape(&view), ["U-1:", "U-1-F1-1:U-1", "U-1-F1-2:U-1-F1-1"]);
        assert_eq!(
            with_cuts(&view, core.events_after(0), "demo"),
            view,
            "the cut edit twice"
        );
        Ok(())
    }

    #[test]
    fn an_edit_unit_depends_on_the_id_before_its_last_number() -> R {
        let dir = TestDir::new("centerplan", "origin")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for id in ["A-F1-F12", "E", "B-F", "C-Fx"] {
            let data = json!({"id": id, "item": "P", "title": "t", "what": "w", "files": ["a.rs"], "size": 5,
                "check": "c", "deps": ["B"]});
            core.record(draft_in("kapel", "edit_unit_added", Role::Program, Some(id), data))?;
        }
        let view = with_cuts(&plan()?, core.events_after(0), "kapel");
        assert_eq!(shape(&view)[3..], ["A-F1-F12:A-F1", "E:", "B-F:", "C-Fx:"]);
        Ok(())
    }
}
