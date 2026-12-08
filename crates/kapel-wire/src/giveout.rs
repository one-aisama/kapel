//! Give-out of the next unit: usage threshold, give-out check, then the unit runs (R-091, R-039, R-016).

use crate::pick::statuses;
use crate::refusals::record_hold;
use crate::safetyheld::{covered_spots, record_spots_held, safety_nets_on};
use crate::safetynet::{SAFETY_NET, spots_without_net};
use crate::status::{MoveRecordError, record_move_in};
use crate::usageguard::{check_usage, give_out};
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_journal::event::{HOT_SPOTS_FOUND, HotSpotsFound};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{Condition, GiveOutFacts, MoveProof, PlanFile, Refusal, RefusalKind, UsageReading};
use kapel_project::card::ProjectKind;
use kapel_project::projectfolders::project_folders;
use kapel_project::registry::registry;
use std::collections::HashMap;
use std::path::PathBuf;

/// What the plan cannot know when a unit is given out.
#[derive(Debug, Clone, Default)]
pub struct GiveOutInputs {
    pub base_tip: Option<String>,
    pub env_version_checked: bool,
    pub known_requirements: Vec<String>,
}

/// Why a unit was not given out.
#[derive(Debug)]
pub enum GiveOutError {
    Refused(Vec<Refusal>),
    Move(MoveRecordError),
    Core(CoreError),
}

impl From<CoreError> for GiveOutError {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

impl From<MoveRecordError> for GiveOutError {
    fn from(e: MoveRecordError) -> Self {
        Self::Move(e)
    }
}

/// Refuses a unit of an existing project while the hot spots of its primary folder, on any device, are not
/// read, or when it touches a hot spot without a done safety net (R-111), unless the setting safety_nets is off.
/// The paths are the open spots, if those hold it.
fn safety_net_hold(
    events: &[Recorded],
    project: &str,
    plan: &PlanFile,
    unit_id: &str,
    statuses: &HashMap<String, UnitStatus>,
) -> Option<(Refusal, Vec<String>)> {
    let unit = plan.units.iter().find(|u| u.id == unit_id)?;
    let existing = registry(events)
        .iter()
        .any(|reg| reg.card.name == project && reg.card.kind == ProjectKind::Existing);
    if !existing || !safety_nets_on(events, project) {
        return None;
    }
    let latest = events
        .iter()
        .rev()
        .map(|r| r.event())
        .find(|e| e.project == project && e.kind == HOT_SPOTS_FOUND);
    let Some(latest) = latest else {
        let has_folder = project_folders(project, events).is_some();
        let unread = || Refusal {
            kind: RefusalKind::Condition(Condition::OwnBase),
            reason: format!("Unit {unit_id} waits: hot spots not read yet."),
        };
        return has_folder.then(|| (unread(), Vec::new()));
    };
    let net_item = plan
        .items
        .iter()
        .any(|i| i.id == unit.item && i.title.starts_with(SAFETY_NET));
    if net_item || unit.title.starts_with(SAFETY_NET) {
        return None;
    }
    let found: HotSpotsFound = serde_json::from_value(latest.data.clone()?).ok()?;
    let spots: Vec<String> = found.spots.into_iter().map(|s| s.path).collect();
    let covered = covered_spots(plan, statuses);
    let open = spots_without_net(&unit.files, &spots, &covered);
    if open.is_empty() {
        return None;
    }
    let hold = Refusal {
        kind: RefusalKind::Condition(Condition::OwnBase),
        reason: format!(
            "Unit {unit_id} waits for a safety-net test at the hot spot {}.",
            open.join(", ")
        ),
    };
    Some((hold, open))
}

/// Checks usage, then the give-out conditions; on success records the unit as running (R-091, R-039).
#[allow(clippy::too_many_arguments, reason = "the signature is fixed by the unit task")]
pub fn give_out_next(
    core: &mut Core,
    project: &str,
    plan: &PlanFile,
    unit_id: &str,
    inputs: &GiveOutInputs,
    reading: UsageReading,
    settings: &Settings,
    running_subcenters: &[String],
) -> Result<(), GiveOutError> {
    let stop = check_usage(core, reading, settings, running_subcenters)?;
    let facts = GiveOutFacts {
        statuses: statuses(core, project),
        base_tip: inputs.base_tip.clone(),
        env_version_checked: inputs.env_version_checked,
        known_requirements: inputs.known_requirements.clone(),
    };
    give_out(plan, unit_id, &facts, &stop).map_err(GiveOutError::Refused)?;
    let check = plan
        .units
        .iter()
        .find(|u| u.id == unit_id)
        .map_or("", |u| u.check.as_str());
    let local = project_folders(project, core.events_after(0)).map(|folders| folders.primary);
    let folder = local
        .filter(|primary| primary.device == "local")
        .map(|primary| PathBuf::from(primary.folder));
    if let Err(reason) = crate::checkcmd::startable_in(check, folder.as_deref()) {
        let kind = RefusalKind::Condition(Condition::Check);
        return Err(GiveOutError::Refused(vec![Refusal { kind, reason }]));
    }
    if let Some((hold, open)) = safety_net_hold(core.events_after(0), project, plan, unit_id, &facts.statuses) {
        record_hold(core, project, unit_id, &hold)?;
        record_spots_held(core, project, unit_id, &open)?;
        return Err(GiveOutError::Refused(vec![hold]));
    }
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    record_move_in(core, project, unit_id, UnitStatus::Running, Role::Program, &proof)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::pick::enlist;
    use crate::projectlife::switch_project_system;
    use crate::refusals::record_refusal;
    use crate::safetyheld::SAFETY_NET_HELD;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_plan::parse_plan;
    use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
    use kapel_project::registry::{register_next, registration_event};
    use kapel_system::record::Author;
    use kapel_system::system::System;

    const PLAN: &str = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n\
        unit = [{ id = \"U-1\", item = \"P-1\", title = \"t\", files = [\"a.rs\"], size = 50, check = \"cargo test\", what = \"w\", deps = [DEPS] }]";

    fn inputs() -> GiveOutInputs {
        GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        }
    }

    fn run(name: &str, deps: &str, percent: u32) -> (Result<(), GiveOutError>, Vec<String>, Option<UnitStatus>) {
        let dir = TestDir::new("giveout", name).unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        for id in ["U-0", "U-1"] {
            record_move_in(&mut core, "demo", id, UnitStatus::InList, Role::Program, &proof).unwrap();
        }
        let plan = parse_plan(&PLAN.replace("DEPS", deps)).unwrap();
        let before = core.events_after(0).len();
        let result = give_out_next(
            &mut core,
            "demo",
            &plan,
            "U-1",
            &inputs(),
            UsageReading { percent },
            &Settings::default(),
            &[],
        );
        let kinds = core
            .events_after(0)
            .iter()
            .skip(before)
            .map(|r| r.event().kind.clone())
            .collect();
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        (result, kinds, status)
    }

    #[test]
    fn a_unit_without_deps_is_given_out_and_runs() {
        let (result, _, status) = run("ok", "", 10);
        assert!(result.is_ok());
        assert_eq!(status, Some(UnitStatus::Running));
    }

    #[test]
    fn a_check_the_core_cannot_start_refuses_with_the_check_condition() {
        let dir = TestDir::new("giveout", "prose-check").unwrap();
        let mut core = Core::open(&dir.join("journal.jsonl")).unwrap();
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "demo", "U-1", UnitStatus::InList, Role::Program, &proof).unwrap();
        let text = PLAN
            .replace("DEPS", "")
            .replace("\"cargo test\"", "\"Make sure the parser works\"");
        let plan = parse_plan(&text).unwrap();
        let reading = UsageReading { percent: 10 };
        let result = give_out_next(
            &mut core,
            "demo",
            &plan,
            "U-1",
            &inputs(),
            reading,
            &Settings::default(),
            &[],
        );
        let Err(GiveOutError::Refused(refusals)) = result else {
            panic!("expected a refusal");
        };
        assert_eq!(refusals.len(), 1);
        assert_eq!(refusals[0].kind, RefusalKind::Condition(Condition::Check));
        assert!(refusals[0].reason.contains("Make"));
        let status = core.units().iter().find(|u| u.id == "U-1").and_then(|u| u.status);
        assert_eq!(status, Some(UnitStatus::InList));
    }

    #[test]
    fn usage_at_stop_records_usage_stop_and_refuses() {
        let (result, kinds, status) = run("stop", "", 99);
        assert!(matches!(result, Err(GiveOutError::Refused(_))));
        assert_eq!(kinds, ["usage_stop", "waiting_notice"]);
        assert_eq!(status, Some(UnitStatus::InList));
    }

    #[test]
    fn an_unfinished_dependency_refuses_with_nothing_recorded() {
        let (result, kinds, status) = run("dep", "\"U-0\"", 10);
        assert!(matches!(result, Err(GiveOutError::Refused(_))));
        assert!(kinds.is_empty());
        assert_eq!(status, Some(UnitStatus::InList));
    }

    fn who(role: Role) -> Who {
        Who {
            role,
            session: None,
            env: None,
            model: None,
        }
    }

    fn register_existing(core: &mut Core, role: Role) -> Result<(), Box<dyn std::error::Error>> {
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
        let reg = register_next(&[], "demo", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(role))?)?;
        Ok(())
    }

    #[test]
    fn a_unit_waits_until_the_hot_spots_of_a_folder_on_any_device_are_read() -> Result<(), Box<dyn std::error::Error>> {
        for device in ["local", "other"] {
            let dir = TestDir::new("giveout", device)?;
            let mut core = Core::open(&dir.join("journal.jsonl"))?;
            register_existing(&mut core, Role::Program)?;
            let folders = ProjectFolders {
                primary: DeviceFolder {
                    device: device.into(),
                    folder: "/p".into(),
                },
                others: vec![],
            };
            let set = folders_event("demo", who(Role::Owner), &folders).map_err(|e| format!("{e:?}"))?;
            core.record(set)?;
            let plan = parse_plan(&PLAN.replace("DEPS", "")).map_err(|e| format!("{e:?}"))?;
            enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
            let give = |core: &mut Core| {
                let reading = UsageReading { percent: 10 };
                give_out_next(
                    core,
                    "demo",
                    &plan,
                    "U-1",
                    &inputs(),
                    reading,
                    &Settings::default(),
                    &[],
                )
            };
            let reason = "Unit U-1 waits: hot spots not read yet.";
            assert!(matches!(give(&mut core), Err(GiveOutError::Refused(r)) if r[0].reason == reason));
            let last = core.events_after(0).last().map(|r| r.event().kind.clone());
            assert_eq!(last.as_deref(), Some("give_out_refused"));
            let spots = serde_json::json!({"spots": [], "commit": "abc"});
            core.record(draft_in("demo", HOT_SPOTS_FOUND, Role::Program, None, spots))?;
            assert!(give(&mut core).is_ok());
        }
        Ok(())
    }

    #[test]
    fn a_unit_on_a_hot_spot_waits_for_its_safety_net() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("giveout", "safetynet")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let unit = |id: &str, title: &str, file: &str| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"{title}\"\nfiles = [\"{file}\"]\n\
                 size = 50\ncheck = \"cargo test\"\nwhat = \"w\"\n"
            )
        };
        let text = [
            "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n".to_string(),
            unit("U-1", "t", "hot.rs"),
            unit("U-2", "Safety net: hot.rs", "hot.rs"),
            unit("U-3", "t", "calm.rs"),
        ];
        let plan = parse_plan(&text.concat()).map_err(|e| format!("{e:?}"))?;
        register_existing(&mut core, Role::Program)?;
        let spots = serde_json::json!({"spots": [{"path": "hot.rs", "changes": 9}], "commit": "abc"});
        core.record(draft_in("demo", HOT_SPOTS_FOUND, Role::Program, None, spots))?;
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        let waits = Refusal {
            kind: RefusalKind::Condition(Condition::OwnBase),
            reason: "Unit U-1 depends on U-0, which is not done.".into(),
        };
        record_refusal(&mut core, "demo", "U-1", &[waits])?;
        let reasons = |core: &Core| -> Vec<String> {
            core.events_after(0)
                .iter()
                .map(|r| r.event())
                .filter(|e| e.kind == "give_out_refused")
                .filter_map(|e| Some(e.data.as_ref()?["reasons"].to_string()))
                .collect()
        };
        let give = |core: &mut Core, id: &str| {
            let reading = UsageReading { percent: 10 };
            give_out_next(core, "demo", &plan, id, &inputs(), reading, &Settings::default(), &[])
        };
        let held = |result: Result<(), GiveOutError>| matches!(result, Err(GiveOutError::Refused(r)) if r[0].reason.contains("hot.rs"));
        assert!(held(give(&mut core, "U-1")));
        let journaled = reasons(&core);
        assert_eq!(journaled.len(), 2);
        assert!(journaled[1].contains("hot.rs"));
        assert!(give(&mut core, "U-3").is_ok());
        assert!(give(&mut core, "U-2").is_ok());
        assert!(held(give(&mut core, "U-1")));
        assert_eq!(reasons(&core).len(), 2);
        let named: Vec<_> = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind == SAFETY_NET_HELD)
            .map(|e| (e.who.role, e.unit.clone(), e.data.clone()))
            .collect();
        let spot = serde_json::json!({"spot": "hot.rs"});
        assert_eq!(named, [(Role::Program, Some("U-1".to_string()), Some(spot))]);
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        use UnitStatus::{AtGate, Done, InMergeQueue, Merged};
        for to in [AtGate, InMergeQueue, Merged, Done] {
            record_move_in(&mut core, "demo", "U-2", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        assert!(give(&mut core, "U-1").is_ok());
        Ok(())
    }

    #[test]
    fn safety_nets_off_holds_no_unit_for_hot_spots() -> Result<(), Box<dyn std::error::Error>> {
        for (value, read) in [("on", false), ("on", true), ("off", false), ("off", true)] {
            let dir = TestDir::new("giveout", &format!("nets-{value}-{read}"))?;
            let mut core = Core::open(&dir.join("journal.jsonl"))?;
            register_existing(&mut core, Role::Program)?;
            let declared = format!(
                "name = 'safety_nets'\ngroup = 'tests'\ndomain = {{ values = ['off', 'on'] }}\n\
                 default = '{value}'\nreason = 'r'"
            );
            let element = |id: &str, kind, text: String| Element {
                id: id.into(),
                kind,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text,
            };
            let made = System {
                name: "s".into(),
                logic: "build".into(),
                steps: vec![],
                rules: vec![],
                utilities: vec![],
                hooks: vec![],
                watchers: vec![],
                counters: vec![],
                plan_template: "template".into(),
                package: Package {
                    version: Version(1),
                    elements: vec![
                        element("guard", ElementKind::Guard, "g".into()),
                        element("safety_nets", ElementKind::Setting, declared),
                    ],
                    docs: vec![],
                },
            };
            let session = Some("s7".into());
            let author = Author::new(Who {
                session,
                ..who(Role::Center)
            })
            .map_err(|e| format!("{e:?}"))?;
            let asked = Asked {
                project: "demo",
                actor: &Actor::Center,
                author: &author,
            };
            create_system(&mut core, asked, made).map_err(|e| format!("{e:?}"))?;
            switch_project_system(&mut core, "demo", who(Role::Owner), "s")?;
            let folders = ProjectFolders {
                primary: DeviceFolder {
                    device: "local".into(),
                    folder: "/p".into(),
                },
                others: vec![],
            };
            let set = folders_event("demo", who(Role::Owner), &folders).map_err(|e| format!("{e:?}"))?;
            core.record(set)?;
            if read {
                let spots = serde_json::json!({"spots": [{"path": "a.rs", "changes": 9}], "commit": "abc"});
                core.record(draft_in("demo", HOT_SPOTS_FOUND, Role::Program, None, spots))?;
            }
            let plan = parse_plan(&PLAN.replace("DEPS", "")).map_err(|e| format!("{e:?}"))?;
            enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
            let reading = UsageReading { percent: 10 };
            let settings = Settings::default();
            let result = give_out_next(&mut core, "demo", &plan, "U-1", &inputs(), reading, &settings, &[]);
            assert_eq!(result.is_ok(), value == "off", "{value} {read}: {result:?}");
        }
        Ok(())
    }

    #[test]
    fn a_safety_net_item_covers_its_spot_when_all_its_units_are_finished() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("giveout", "netitem")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let unit = |id: &str, item: &str| {
            format!(
                "[[unit]]\nid = \"{id}\"\nitem = \"{item}\"\ntitle = \"t\"\nfiles = [\"hot.rs\"]\n\
                 size = 50\ncheck = \"cargo test\"\nwhat = \"w\"\n"
            )
        };
        let text = [
            "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }, \
             { id = \"P-2\", title = \"Safety net: hot.rs\", parent = [\"R-1\"], wave = 1 }]\n"
                .to_string(),
            unit("U-1", "P-1"),
            unit("U-2", "P-2"),
            unit("U-3", "P-2"),
        ];
        let plan = parse_plan(&text.concat()).map_err(|e| format!("{e:?}"))?;
        register_existing(&mut core, Role::Program)?;
        let spots = serde_json::json!({"spots": [{"path": "hot.rs", "changes": 9}], "commit": "abc"});
        core.record(draft_in("demo", HOT_SPOTS_FOUND, Role::Program, None, spots))?;
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        let give = |core: &mut Core, id: &str| {
            let reading = UsageReading { percent: 10 };
            give_out_next(core, "demo", &plan, id, &inputs(), reading, &Settings::default(), &[])
        };
        assert!(give(&mut core, "U-2").is_ok());
        let proof = MoveProof {
            merged: true,
            full_run_green: true,
        };
        use UnitStatus::{AtGate, Done, Dropped, InMergeQueue, Merged};
        for to in [AtGate, InMergeQueue, Merged, Done] {
            record_move_in(&mut core, "demo", "U-2", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        assert!(matches!(give(&mut core, "U-1"), Err(GiveOutError::Refused(_))));
        record_move_in(&mut core, "demo", "U-3", Dropped, Role::Center, &proof).map_err(|e| format!("{e:?}"))?;
        assert!(give(&mut core, "U-1").is_ok());
        Ok(())
    }
}
