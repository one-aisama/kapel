//! Build loop: enters plan units in the list and gives out the next ready one (R-091, R-039).

use crate::confirmgate::awaits_confirm;
use crate::giveout::{GiveOutError, GiveOutInputs, give_out_next};
use crate::outcomeview::held;
use crate::refusals::record_refusal;
use crate::ruleunit::{is_rule_unit, one_per_item};
use crate::safetyheld::{SAFETY_NET_HELD, covered_spots};
use crate::safetynet::{SAFETY_NET, spots_without_net};
use crate::skeletongate::{awaits_plan, awaits_skeleton};
use crate::status::{MoveRecordError, record_move_in};
use crate::waitslot;
use kapel_core::core::{Core, CoreError};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{Condition, MoveProof, PlanFile, Refusal, RefusalKind, UsageReading, ready_units};
use kapel_project::archiveeffects::gives_out;
use kapel_project::systemuse::given_out_event;
use std::collections::{HashMap, HashSet};

/// The statuses of the units of `project` by unit id.
pub(crate) fn statuses(core: &Core, project: &str) -> HashMap<String, UnitStatus> {
    core.units()
        .into_iter()
        .filter(|u| u.project == project)
        .filter_map(|u| Some((u.id, u.status?)))
        .collect()
}

/// Puts every plan unit that has no status in the journal into the list, in plan order (R-091).
pub fn enlist(core: &mut Core, project: &str, plan: &PlanFile) -> Result<(), MoveRecordError> {
    let known = statuses(core, project);
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    for u in plan.units.iter().filter(|u| !known.contains_key(&u.id)) {
        record_move_in(core, project, &u.id, UnitStatus::InList, Role::Program, &proof)?;
    }
    Ok(())
}

/// What the build loop needs to give out a unit of one project.
pub struct LoopContext<'a> {
    pub plan: &'a PlanFile,
    pub project: &'a str,
    pub inputs: &'a GiveOutInputs,
    pub settings: &'a Settings,
    pub running_subcenters: &'a [String],
    /// The real time in ms since the Unix epoch, against which a unit's idle time is measured (R-119).
    pub now_ms: u64,
}

/// The unit that was given out, if any, and the ready units that were refused on the way.
#[derive(Debug)]
pub struct Picked {
    pub unit: Option<String>,
    pub refused: Vec<(String, Vec<Refusal>)>,
    /// A unit is ready, but the new project has no ready skeleton yet (R-110).
    pub awaiting_skeleton: bool,
}

/// Records the system a just given-out unit works under, if the project has one (R-135).
pub(crate) fn record_system(core: &mut Core, project: &str, unit: &str) -> Result<(), CoreError> {
    if let Some(event) = given_out_event(project, unit, core.events_after(0)) {
        core.record(event)?;
    }
    Ok(())
}

/// Journals `own_base` for every unit in the list that waits on an unfinished dependency (R-037).
fn record_waiting(core: &mut Core, ctx: &LoopContext) -> Result<(), CoreError> {
    let known = statuses(core, ctx.project);
    for u in &ctx.plan.units {
        if known.get(&u.id) != Some(&UnitStatus::InList) {
            continue;
        }
        if let Some(d) = u.deps.iter().find(|d| known.get(*d) != Some(&UnitStatus::Done)) {
            let refusal = Refusal {
                kind: RefusalKind::Condition(Condition::OwnBase),
                reason: format!("Unit {} depends on {d}, which is not done.", u.id),
            };
            record_refusal(core, ctx.project, &u.id, &[refusal])?;
        }
    }
    Ok(())
}

/// The plan without the not yet started units of held items, so that they neither start nor claim files.
/// Whether the unit is a product unit: rule units and safety-net units are not held back by the Plan step.
pub(crate) fn waits_for_plan(plan: &PlanFile, id: &str) -> bool {
    let Some(unit) = plan.units.iter().find(|u| u.id == id) else {
        return false;
    };
    let net_item = plan
        .items
        .iter()
        .any(|i| i.id == unit.item && i.title.starts_with(SAFETY_NET));
    !is_rule_unit(plan, id) && !net_item && !unit.title.starts_with(SAFETY_NET)
}

fn without_held(core: &Core, ctx: &LoopContext) -> PlanFile {
    let (held, known) = (held(core.events_after(0), ctx.project), statuses(core, ctx.project));
    let waiting = |id: &str| matches!(known.get(id), None | Some(UnitStatus::InList | UnitStatus::WaitsSlot));
    let mut open = ctx.plan.clone();
    let redirected = redirected_units(core, ctx.project);
    open.units
        .retain(|u| !waiting(&u.id) || !(held.contains(&u.item) || redirected.contains(&u.id)));
    let spots = held_spots(core, ctx.project);
    let covered = covered_spots(ctx.plan, &known);
    let title = |u: &kapel_plan::Unit| {
        let item = ctx.plan.items.iter().find(|i| i.id == u.item).map(|i| i.title.as_str());
        [Some(u.title.as_str()), item]
            .into_iter()
            .flatten()
            .find(|t| t.starts_with(SAFETY_NET))
            .map(str::to_string)
    };
    let nets: Vec<(String, String)> = ctx
        .plan
        .units
        .iter()
        .filter(|u| !matches!(known.get(&u.id), Some(UnitStatus::Done | UnitStatus::Dropped)))
        .filter_map(|u| Some((u.id.clone(), title(u)?.strip_prefix(SAFETY_NET)?.trim().to_string())))
        .collect();
    open.units.retain(|u| {
        let uncovered = spots_without_net(&u.files, &spots, &covered);
        let waits_for_net =
            title(u).is_none() && waiting(&u.id) && nets.iter().any(|(_, spot)| uncovered.contains(spot));
        !waits_for_net
    });
    open
}

/// The units of the project whose last `view_redirected` has no later `center_decision` or `center_gave_up` (R-046).
fn redirected_units(core: &Core, project: &str) -> HashSet<String> {
    let mut held = HashSet::new();
    for e in core
        .events_after(0)
        .iter()
        .map(|r| r.event())
        .filter(|e| e.project == project)
    {
        let Some(unit) = e.unit.clone() else { continue };
        match e.kind.as_str() {
            "view_redirected" => held.insert(unit),
            "center_decision" | "center_gave_up" => held.remove(&unit),
            _ => false,
        };
    }
    held
}

/// The hot spots that `safety_net_held` events of the project name.
fn held_spots(core: &Core, project: &str) -> Vec<String> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let own = events.filter(|e| e.project == project && e.kind == SAFETY_NET_HELD);
    own.filter_map(|e| Some(e.data.as_ref()?["spot"].as_str()?.to_string()))
        .collect()
}

/// Gives out the first ready product unit in plan order that is not refused, at most one per call; when none is given out
/// and no usage threshold refusal came, the same loop runs over the ready rule units (R-087). A usage threshold refusal ends the call. A new project before a ready skeleton an existing one before the
/// confirmed view and an archived project get none (R-091, R-039, R-110, R-111, R-134).
pub fn give_out_ready(core: &mut Core, ctx: &LoopContext, reading: UsageReading) -> Result<Picked, MoveRecordError> {
    enlist(core, ctx.project, ctx.plan)?;
    let open = without_held(core, ctx);
    waitslot::sync(core, ctx.project, &open)?;
    let mut picked = Picked {
        unit: None,
        refused: Vec::new(),
        awaiting_skeleton: false,
    };
    if !gives_out(ctx.project, core.events_after(0)) || awaits_confirm(ctx.project, core.events_after(0)) {
        return Ok(picked);
    }
    let current = statuses(core, ctx.project);
    let mut ready = ready_units(&open, &current);
    let one_at_a_time = one_per_item(&open, &ready, &current);
    ready.retain(|id| !one_at_a_time.contains(id));
    if !ready.is_empty() && awaits_skeleton(ctx.project, core.events_after(0)) {
        picked.awaiting_skeleton = true;
        return Ok(picked);
    }
    record_waiting(core, ctx)?;
    let (rules, mut products): (Vec<&str>, Vec<&str>) = ready.into_iter().partition(|id| is_rule_unit(&open, id));
    if awaits_plan(ctx.project, core.events_after(0)) {
        products.retain(|id| !waits_for_plan(ctx.plan, id));
    }
    for group in [products, rules] {
        let mut usage_stop = false;
        for id in group {
            let result = give_out_next(
                core,
                ctx.project,
                ctx.plan,
                id,
                ctx.inputs,
                reading,
                ctx.settings,
                ctx.running_subcenters,
            );
            match result {
                Ok(()) => {
                    record_system(core, ctx.project, id)?;
                    waitslot::sync(core, ctx.project, &open)?;
                    picked.unit = Some(id.to_string());
                    break;
                }
                Err(GiveOutError::Refused(refusals)) => {
                    record_refusal(core, ctx.project, id, &refusals)?;
                    usage_stop = refusals.iter().any(|r| r.kind == RefusalKind::UsageThreshold);
                    picked.refused.push((id.to_string(), refusals));
                    if usage_stop {
                        break;
                    }
                }
                Err(GiveOutError::Move(e)) => return Err(e),
                Err(GiveOutError::Core(e)) => return Err(e.into()),
            }
        }
        if picked.unit.is_some() || usage_stop {
            break;
        }
    }
    Ok(picked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::status::status_event_in;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_journal::event::HOT_SPOTS_FOUND;
    use kapel_plan::parse_plan;
    use kapel_project::card::ProjectKind;
    use kapel_project::registry::{register_next, registration_event};

    const PLAN: &str = r#"
        wave = 1
        item = [{ id = "P-1", title = "t", parent = ["R-1"], wave = 1 }]
        [[unit]]
        id = "U-1"
        item = "P-1"
        title = "t"
        files = ["a.rs"]
        size = 50
        check = "cargo test"
        what = "w"
        [[unit]]
        id = "U-2"
        item = "P-1"
        title = "t"
        files = ["b.rs"]
        size = 50
        check = "cargo test"
        what = "w"
        deps = ["U-1"]
    "#;

    /// The units and conditions of the journaled refusals.
    fn journaled(core: &Core) -> Vec<(String, serde_json::Value)> {
        core.events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind == "give_out_refused")
            .filter_map(|e| Some((e.unit.clone()?, e.data.as_ref()?["conditions"].clone())))
            .collect()
    }

    #[test]
    fn enlisting_records_each_plan_unit_once() {
        let dir = TestDir::new("pick", "enlist").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        let opened = core.events_after(0).len();
        enlist(&mut core, "demo", &plan).unwrap();
        let moved: Vec<_> = core.events_after(0)[opened..]
            .iter()
            .map(|r| r.event().unit.as_deref())
            .collect();
        assert_eq!(moved, [Some("U-1"), Some("U-2")]);
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::InList);
        let before = core.events_after(0).len();
        enlist(&mut core, "demo", &plan).unwrap();
        assert_eq!(core.events_after(0).len(), before);
    }

    #[test]
    fn each_call_gives_out_at_most_the_next_ready_unit() {
        let dir = TestDir::new("pick", "giveout").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let first = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        assert_eq!(first.unit.as_deref(), Some("U-1"));
        assert!(first.refused.is_empty());
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::Running);
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::InList);
        let second = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        assert_eq!(second.unit, None);
        assert!(second.refused.is_empty());
        assert_eq!(journaled(&core), [("U-2".to_string(), serde_json::json!(["own_base"]))]);
    }

    #[test]
    fn a_rule_unit_is_given_out_only_when_no_product_unit_is_ready() {
        let dir = TestDir::new("pick", "ruleunit").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let text = PLAN
            .replace("deps = [\"U-1\"]", "")
            .replacen("item = \"P-1\"", "item = \"RULE-1\"", 1)
            .replace(
                "wave = 1 }]",
                "wave = 1 }, { id = \"RULE-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]",
            );
        let plan = parse_plan(&text).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        let first = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(first.unit.as_deref(), Some("U-2"));
        assert!(first.refused.is_empty());
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
        let second = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(second.unit.as_deref(), Some("U-1"));
    }

    #[test]
    fn two_ready_units_of_one_rule_item_are_given_out_one_after_the_other() {
        let dir = TestDir::new("pick", "oneitem").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let text = PLAN
            .replace("deps = [\"U-1\"]", "")
            .replace("item = \"P-1\"", "item = \"RULE-1\"")
            .replace("{ id = \"P-1\"", "{ id = \"RULE-1\"");
        let plan = parse_plan(&text).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        let first = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(first.unit.as_deref(), Some("U-1"));
        let held = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(held.unit, None);
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        for to in [
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
            UnitStatus::Merged,
            UnitStatus::Done,
        ] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).unwrap();
        }
        let later = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(later.unit.as_deref(), Some("U-2"));
    }

    #[test]
    fn enlist_and_give_out_events_carry_the_given_project() {
        let dir = TestDir::new("pick", "project").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        let moves: Vec<_> = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.unit.is_some() && e.kind.starts_with("status"))
            .collect();
        assert_eq!(moves.len(), 3);
        assert!(moves.iter().all(|e| e.project == "demo"));
    }

    #[test]
    fn a_refused_unit_does_not_stop_the_next_ready_one() {
        let dir = TestDir::new("pick", "refused").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        // Both units are ready; U-1 moves to an item whose parent requirement is not known.
        let text = PLAN
            .replace("deps = [\"U-1\"]", "")
            .replacen("item = \"P-1\"", "item = \"P-2\"", 1)
            .replace(
                "wave = 1 }]",
                "wave = 1 }, { id = \"P-2\", title = \"t\", parent = [\"R-2\"], wave = 1 }]",
            );
        let plan = parse_plan(&text).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let picked = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        assert_eq!(picked.unit.as_deref(), Some("U-2"));
        let refused: Vec<_> = picked.refused.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(refused, ["U-1"]);
        let reasons = &picked.refused[0].1;
        assert!(reasons.iter().all(|r| r.kind != RefusalKind::UsageThreshold));
        let expected = ("U-1".to_string(), serde_json::json!(["requirement_link"]));
        assert_eq!(journaled(&core), [expected]);
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::Running);
    }

    #[test]
    fn a_refused_product_unit_does_not_hold_a_ready_rule_unit() {
        let dir = TestDir::new("pick", "refused-rule").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let text = PLAN
            .replace("deps = [\"U-1\"]", "")
            .replacen("item = \"P-1\"", "item = \"P-2\"", 1)
            .replace("item = \"P-1\"", "item = \"RULE-1\"")
            .replace(
                "wave = 1 }]",
                "wave = 1 }, { id = \"P-2\", title = \"t\", parent = [\"R-2\"], wave = 1 }, \
                 { id = \"RULE-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]",
            );
        let plan = parse_plan(&text).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let picked = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        assert_eq!(picked.unit.as_deref(), Some("U-2"));
        let refused: Vec<_> = picked.refused.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(refused, ["U-1"]);
    }

    #[test]
    fn a_product_unit_that_passes_leaves_the_rule_unit_in_the_list() {
        let dir = TestDir::new("pick", "product-first").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let text = PLAN
            .replace("deps = [\"U-1\"]", "")
            .replacen("item = \"P-1\"", "item = \"RULE-1\"", 1)
            .replace(
                "wave = 1 }]",
                "wave = 1 }, { id = \"RULE-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]",
            );
        let plan = parse_plan(&text).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let picked = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        assert_eq!(picked.unit.as_deref(), Some("U-2"));
        assert!(picked.refused.is_empty());
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
    }

    #[test]
    fn a_usage_refusal_on_a_product_unit_does_not_try_the_rule_units() {
        let dir = TestDir::new("pick", "usage-rule").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let text = PLAN
            .replace("deps = [\"U-1\"]", "")
            .replacen("item = \"P-1\"", "item = \"RULE-1\"", 1)
            .replace(
                "wave = 1 }]",
                "wave = 1 }, { id = \"RULE-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]",
            );
        let plan = parse_plan(&text).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let picked = give_out_ready(&mut core, &ctx, UsageReading { percent: 99 }).unwrap();
        assert_eq!(picked.unit, None);
        assert_eq!(picked.refused.len(), 1);
        assert_eq!(picked.refused[0].0, "U-2");
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
    }

    #[test]
    fn usage_at_stop_gives_nothing_and_records_one_usage_stop() {
        let dir = TestDir::new("pick", "usage").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        // Without the dependency both units are ready, so the call must end at the first refusal.
        let plan = parse_plan(&PLAN.replace("deps = [\"U-1\"]", "")).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let picked = give_out_ready(&mut core, &ctx, UsageReading { percent: 99 }).unwrap();
        assert_eq!(picked.unit, None);
        assert_eq!(picked.refused.len(), 1);
        assert_eq!(picked.refused[0].0, "U-1");
        let events = core.events_after(0);
        let stops = events.iter().filter(|r| r.event().kind == "usage_stop").count();
        assert_eq!(stops, 1);
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
    }

    #[test]
    fn a_unit_id_shared_with_another_project_is_decided_from_its_own_status() {
        let dir = TestDir::new("pick", "shared").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        enlist(&mut core, "demo", &plan).unwrap();
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        // The other project works on its own U-1; it is told apart by the project only.
        let mut from = None;
        for to in [UnitStatus::InList, UnitStatus::Running] {
            let event = status_event_in("other", "U-1", from, to, Role::Program, &proof).unwrap();
            core.record(event).unwrap();
            from = Some(to);
        }
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::InList);
        assert_eq!(statuses(&core, "other")["U-1"], UnitStatus::Running);
        assert_eq!(statuses(&core, "other").len(), 1);
        assert_eq!(ready_units(&plan, &statuses(&core, "demo")), ["U-1"]);
        assert!(ready_units(&plan, &statuses(&core, "other")).is_empty());
    }

    #[test]
    fn a_unit_held_for_its_net_does_not_claim_files_against_the_net() {
        let dir = TestDir::new("pick", "netclaim").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let unit = |id: &str, title: &str| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"{title}\"\nfiles = [\"hot.rs\"]\n\
                 size = 50\ncheck = \"cargo test\"\nwhat = \"w\"\n"
            )
        };
        let head = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n";
        let plan = parse_plan(&[head, &unit("U-1", "t"), &unit("U-2", "Safety net: hot.rs")].concat()).unwrap();
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let reg = register_next(&[], "demo", ProjectKind::Existing, &package).unwrap();
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&reg, who).unwrap()).unwrap();
        let spots = serde_json::json!({"spots": [{"path": "hot.rs", "changes": 9}], "commit": "abc"});
        core.record(draft_in("demo", HOT_SPOTS_FOUND, Role::Program, None, spots))
            .unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        let first = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(
            first.refused.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            ["U-1"]
        );
        let next = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert!(first.unit.as_deref() == Some("U-2") || next.unit.as_deref() == Some("U-2"));
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::Running);
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        for to in [
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
            UnitStatus::Merged,
            UnitStatus::Done,
        ] {
            record_move_in(&mut core, "demo", "U-2", to, Role::Program, &proof).unwrap();
        }
        let last = give_out_ready(&mut core, &ctx, reading).unwrap();
        assert_eq!(last.unit.as_deref(), Some("U-1"));
    }

    /// Records one event of `kind` for `unit` of `project`.
    fn note(core: &mut Core, project: &str, kind: &str, unit: &str) {
        core.record(draft_in(
            project,
            kind,
            Role::Program,
            Some(unit),
            serde_json::json!({}),
        ))
        .unwrap();
    }

    /// Gives out one unit of the two-unit plan with independent files and says which one it was.
    fn given_after(name: &str, events: &[(&str, &str, &str)]) -> Option<String> {
        let dir = TestDir::new("pick", &format!("redirected-{name}")).unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let unit = |id: &str, file: &str| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"{file}\"]\nsize = 50\ncheck = \"cargo test\"\nwhat = \"w\"\n"
            )
        };
        let head = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n";
        let plan = parse_plan(&[head, &unit("U-1", "a.rs"), &unit("U-2", "b.rs")].concat()).unwrap();
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        let reg = register_next(&[], "demo", ProjectKind::Existing, &package).unwrap();
        let who = Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        core.record(registration_event(&reg, who).unwrap()).unwrap();
        for (project, kind, id) in events {
            note(&mut core, project, kind, id);
        }
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        give_out_ready(&mut core, &ctx, UsageReading { percent: 10 })
            .unwrap()
            .unit
    }

    #[test]
    fn a_redirected_unit_is_held_and_the_next_ready_one_is_given_out() {
        assert_eq!(
            given_after("held", &[("demo", "view_redirected", "U-1")]).as_deref(),
            Some("U-2")
        );
    }

    #[test]
    fn a_center_decision_or_giving_up_releases_the_redirected_unit() {
        for kind in ["center_decision", "center_gave_up"] {
            let events = [("demo", "view_redirected", "U-1"), ("demo", kind, "U-1")];
            assert_eq!(given_after(kind, &events).as_deref(), Some("U-1"), "{kind}");
        }
    }

    #[test]
    fn a_second_redirect_after_the_decision_holds_the_unit_again() {
        let events = [
            ("demo", "view_redirected", "U-1"),
            ("demo", "center_decision", "U-1"),
            ("demo", "view_redirected", "U-1"),
        ];
        assert_eq!(given_after("again", &events).as_deref(), Some("U-2"));
    }

    #[test]
    fn a_redirect_of_another_project_or_unit_holds_nothing() {
        let events = [("other", "view_redirected", "U-1"), ("demo", "view_redirected", "U-9")];
        assert_eq!(given_after("other", &events).as_deref(), Some("U-1"));
    }

    #[test]
    fn a_running_or_merged_unit_with_a_redirect_stays_in_the_plan() {
        let dir = TestDir::new("pick", "other-status").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let plan = parse_plan(PLAN).unwrap();
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan: &plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let given = give_out_ready(&mut core, &ctx, UsageReading { percent: 10 }).unwrap();
        assert_eq!(given.unit.as_deref(), Some("U-1"));
        note(&mut core, "demo", "view_redirected", "U-1");
        note(&mut core, "demo", "view_redirected", "U-2");
        let ids = |core: &Core| -> Vec<String> { without_held(core, &ctx).units.into_iter().map(|u| u.id).collect() };
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::Running);
        assert_eq!(ids(&core), ["U-1"]);
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        for to in [UnitStatus::AtGate, UnitStatus::InMergeQueue, UnitStatus::Merged] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).unwrap();
        }
        assert_eq!(statuses(&core, "demo")["U-1"], UnitStatus::Merged);
        assert_eq!(ids(&core), ["U-1"]);
    }
}
