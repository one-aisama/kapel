//! A new project gets no unit before its skeleton is ready (R-110, R-091).

use kapel_journal::Recorded;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_project::steplog::progress;
use kapel_project::template::Step;

fn template_runs(project: &str, events: &[Recorded]) -> bool {
    let registered = registry(events).into_iter().find(|reg| reg.card.name == project);
    let added = || {
        let mut events = events.iter().map(Recorded::event);
        events.any(|e| e.kind == "project_created" && e.project == project)
    };
    registered
        .is_some_and(|reg| reg.card.kind == ProjectKind::New || (reg.card.kind == ProjectKind::Existing && added()))
}

/// Whether the template runs for the project (registered as new, or as existing and added by the program with
/// `project_created`) and it has not passed the Skeleton step, which is journaled only after a green build, linter
/// and tests. Unregistered projects and existing ones without that event are not gated here.
pub fn awaits_skeleton(project: &str, events: &[Recorded]) -> bool {
    template_runs(project, events) && !matches!(progress(project, events).next(), None | Some(Step::Plan))
}

/// Whether the template runs for the project and its next step is Plan, so the plan file is not accepted yet.
pub fn awaits_plan(project: &str, events: &[Recorded]) -> bool {
    template_runs(project, events) && progress(project, events).next() == Some(Step::Plan)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::buildloop::tests::StandIn;
    use crate::buildloop::{Signal, StepOutcome, step};
    use crate::giveout::GiveOutInputs;
    use crate::mergeapply::finish_and_give_out;
    use crate::pick::{LoopContext, enlist, give_out_ready, statuses};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_metrics::settings::Settings;
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, PlanFile, UsageReading, parse_plan};
    use kapel_project::registry::{register_next, registration_event};
    use kapel_project::steplog::step_event;
    use kapel_runs::run::RunId;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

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
    "#;

    fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    fn register(core: &mut Core, kind: ProjectKind) -> Outcome {
        let default = Package {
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
        let reg = register_next(&[], "demo", kind, &default).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who())?)?;
        Ok(())
    }

    fn next(core: &mut Core, plan: &PlanFile) -> Result<Vec<StepOutcome>, Box<dyn std::error::Error>> {
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let ctx = LoopContext {
            plan,
            project: "demo",
            inputs: &inputs,
            settings: &Settings::default(),
            running_subcenters: &[],
            now_ms: 0,
        };
        let reading = UsageReading { percent: 10 };
        let done = step(core, &ctx, &mut StandIn(None), reading, Signal::Next);
        Ok(done.map_err(|e| format!("{e:?}"))?)
    }

    fn started() -> StepOutcome {
        StepOutcome::Started {
            unit: "U-1".into(),
            run: RunId(1),
        }
    }

    #[test]
    fn a_new_project_gets_its_first_unit_only_after_the_skeleton_step() -> Outcome {
        let dir = TestDir::new("skeletongate", "new")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        register(&mut core, ProjectKind::New)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::Skeleton) {
            core.record(step_event("demo", passed, who()))?;
        }
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        let recorded = core.events_after(0).len();
        let project = "demo".into();
        assert_eq!(next(&mut core, &plan)?, [StepOutcome::AwaitingSkeleton { project }]);
        // Nothing recorded means no move, no run and no session.
        assert_eq!(core.events_after(0).len(), recorded);
        core.record(step_event("demo", Step::Skeleton, who()))?;
        core.record(step_event("demo", Step::Plan, who()))?;
        assert_eq!(next(&mut core, &plan)?, [started()]);
        Ok(())
    }

    #[test]
    fn a_gated_new_project_with_nothing_ready_is_idle() -> Outcome {
        for (name, path) in [
            ("running", &[UnitStatus::Running][..]),
            ("stuck", &[UnitStatus::Running, UnitStatus::Stuck][..]),
        ] {
            let dir = TestDir::new("skeletongate", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            register(&mut core, ProjectKind::New)?;
            enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
            let proof = MoveProof {
                merged: false,
                full_run_green: false,
            };
            for to in path {
                record_move_in(&mut core, "demo", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            // The gate is closed, so only the lack of a ready unit keeps it silent.
            assert!(awaits_skeleton("demo", core.events_after(0)), "{name}");
            let recorded = core.events_after(0).len();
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
            let picked = give_out_ready(&mut core, &ctx, reading).map_err(|e| format!("{e:?}"))?;
            assert!(!picked.awaiting_skeleton, "{name}");
            assert_eq!(picked.unit, None, "{name}");
            assert!(picked.refused.is_empty(), "{name}");
            assert_eq!(next(&mut core, &plan)?, [StepOutcome::Idle], "{name}");
            assert_eq!(core.events_after(0).len(), recorded, "{name}");
        }
        Ok(())
    }

    #[test]
    fn an_added_existing_project_gets_its_first_unit_only_after_the_skeleton_step() -> Outcome {
        let dir = TestDir::new("skeletongate", "added")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        register(&mut core, ProjectKind::Existing)?;
        let mut created = draft_in("demo", "project_created", Role::Program, None, serde_json::json!({}));
        created.project = "demo".into();
        core.record(created)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::Skeleton) {
            core.record(step_event("demo", passed, who()))?;
        }
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        let project = "demo".into();
        assert_eq!(next(&mut core, &plan)?, [StepOutcome::AwaitingSkeleton { project }]);
        core.record(step_event("demo", Step::Skeleton, who()))?;
        core.record(step_event("demo", Step::Plan, who()))?;
        assert_eq!(next(&mut core, &plan)?, [started()]);
        Ok(())
    }

    #[test]
    fn a_new_project_gets_no_product_unit_until_the_plan_step() -> Outcome {
        let dir = TestDir::new("skeletongate", "plan")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
        register(&mut core, ProjectKind::New)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::Plan) {
            core.record(step_event("demo", passed, who()))?;
        }
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        assert!(awaits_plan("demo", core.events_after(0)));
        let recorded = core.events_after(0).len();
        assert_eq!(next(&mut core, &plan)?, [StepOutcome::Idle]);
        assert_eq!(core.events_after(0).len(), recorded);
        core.record(step_event("demo", Step::Plan, who()))?;
        assert!(!awaits_plan("demo", core.events_after(0)));
        assert_eq!(next(&mut core, &plan)?, [started()]);
        Ok(())
    }

    #[test]
    fn an_added_existing_projects_rule_unit_is_given_out_before_the_plan_step() -> Outcome {
        let dir = TestDir::new("skeletongate", "rule")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(&PLAN.replacen("item = \"P-1\"", "item = \"RULE-1\"", 1).replacen(
            "{ id = \"P-1\"",
            "{ id = \"RULE-1\"",
            1,
        ))
        .map_err(|e| format!("{e:?}"))?;
        register(&mut core, ProjectKind::Existing)?;
        let mut created = draft_in("demo", "project_created", Role::Program, None, serde_json::json!({}));
        created.project = "demo".into();
        core.record(created)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::Plan) {
            core.record(step_event("demo", passed, who()))?;
        }
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        assert!(awaits_plan("demo", core.events_after(0)));
        assert_eq!(next(&mut core, &plan)?, [started()]);
        Ok(())
    }

    fn passed_to_plan(core: &mut Core) -> Outcome {
        register(core, ProjectKind::New)?;
        for passed in Step::all().into_iter().take_while(|s| *s != Step::Plan) {
            core.record(step_event("demo", passed, who()))?;
        }
        Ok(())
    }

    #[test]
    fn a_merged_rule_unit_does_not_give_out_a_product_unit_before_the_plan_step() -> Outcome {
        let dir = TestDir::new("skeletongate", "merged")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let both = PLAN.replacen("item = \"P-1\"", "item = \"RULE-1\"", 1).replace(
            "[[unit]]",
            "[[unit]]\nid = \"U-2\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"b.rs\"]\nsize = 50\ncheck = \"c\"\nwhat = \"w\"\n[[unit]]",
        );
        let plan = parse_plan(&both.replace(
            "[{ id = \"P-1\"",
            "[{ id = \"RULE-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }, { id = \"P-1\"",
        ))
        .map_err(|e| format!("{e:?}"))?;
        passed_to_plan(&mut core)?;
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        let proof = MoveProof {
            merged: true,
            full_run_green: false,
        };
        for to in [
            UnitStatus::Running,
            UnitStatus::AtGate,
            UnitStatus::InMergeQueue,
            UnitStatus::Merged,
        ] {
            record_move_in(&mut core, "demo", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
        }
        let inputs = GiveOutInputs {
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        };
        let reading = UsageReading { percent: 10 };
        let given = finish_and_give_out(
            &mut core,
            "demo",
            &plan,
            "U-1",
            true,
            &inputs,
            reading,
            &Settings::default(),
            &[],
        )
        .map_err(|e| format!("{e:?}"))?;
        assert!(given.is_empty());
        assert_eq!(statuses(&core, "demo")["U-2"], UnitStatus::InList);
        Ok(())
    }

    #[test]
    fn a_safety_net_unit_is_given_out_before_the_plan_step() -> Outcome {
        let dir = TestDir::new("skeletongate", "net")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan(&PLAN.replacen(
            "title = \"t\"\n        files",
            "title = \"Safety net: a.rs\"\n        files",
            1,
        ))
        .map_err(|e| format!("{e:?}"))?;
        passed_to_plan(&mut core)?;
        enlist(&mut core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
        assert!(awaits_plan("demo", core.events_after(0)));
        assert_eq!(next(&mut core, &plan)?, [started()]);
        Ok(())
    }

    #[test]
    fn unregistered_and_existing_projects_are_not_gated() -> Outcome {
        for (name, kind) in [("unregistered", None), ("existing", Some(ProjectKind::Existing))] {
            let dir = TestDir::new("skeletongate", name)?;
            let mut core = Core::open(&dir.join("j.jsonl"))?;
            let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
            if let Some(kind) = kind {
                register(&mut core, kind)?;
            }
            assert_eq!(next(&mut core, &plan)?, [started()], "{name}");
        }
        Ok(())
    }
}
