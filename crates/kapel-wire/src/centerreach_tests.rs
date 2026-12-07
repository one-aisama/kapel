//! Tests: a stuck unit, a question, an owner answer and a remark item reach the central session (R-014, R-141, R-046).

use crate::base::draft_in;
use crate::centercase::{CaseKind, open_cases};
use crate::centerturn::{CenterTurn, center_turn};
use crate::connectionlife::{add_connection, set_project_connections};
use crate::owneritems::{OwnerItem, record_owner_item};
use crate::session::record_created;
use crate::status::record_move_in;
use crate::testdir::TestDir;
use UnitStatus::{InList, Running, Stuck, WaitsAnswer};
use kapel_core::core::Core;
use kapel_env::package::{Package, Version};
use kapel_journal::{KAPEL_WIDE, Who};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, PlanFile, parse_plan};
use kapel_project::card::{ProjectCard, ProjectKind, Registration};
use kapel_project::registry::registration_event;
use kapel_reqs::remark::{Parent, Remark};
use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};
use kapel_system::connection::Connection;
use serde_json::json;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const UNIT: &str = "[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

/// Project "p" whose journal holds only the placeholder `main-p` center and no sub-center.
fn setup(name: &str, units: &str) -> R<(TestDir, Core, PlanFile)> {
    let dir = TestDir::new("centerreach", name)?;
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    let connection = Connection {
        name: "a".into(),
        harness: "claude_code".into(),
        login: "work".into(),
        device: "d1".into(),
    };
    add_connection(&mut core, &connection)?;
    let card = ProjectCard {
        number: 1,
        name: "p".into(),
        kind: ProjectKind::New,
        package: Version(1),
    };
    let package = Package {
        version: Version(1),
        elements: vec![],
        docs: vec![],
    };
    let owner = Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    core.record(registration_event(&Registration { card, package }, owner.clone())?)?;
    set_project_connections(&mut core, "p", owner, &["a".into()], "a")?;
    let placeholder = SessionRecord {
        number: "main-p".into(),
        device: "d1".into(),
        folder: "f".into(),
        role: Role::Center,
        model: "m".into(),
        effort: Effort::Low,
        permissions: Permissions::Default,
        system: SystemRef {
            name: "s".into(),
            package_version: "1".into(),
        },
        variant: RoleVariant::Orchestrator,
        resumes: None,
        started_by: None,
        connection: Some("a".into()),
    };
    record_created(&mut core, &placeholder, "p")?;
    let plan = parse_plan(&format!("wave=1\n{units}")).map_err(|e| format!("{e:?}"))?;
    Ok((dir, core, plan))
}

fn moves(core: &mut Core, path: &[UnitStatus]) -> R {
    let proof = MoveProof {
        merged: false,
        full_run_green: false,
    };
    for to in path {
        record_move_in(core, "p", "U-1", *to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

/// The one open case is of `kind` on `unit`, and the central session starts for it.
fn reaches(core: &Core, plan: &PlanFile, unit: &str, kind: CaseKind) {
    let events = core.events_after(0);
    let found = open_cases(events, "p", plan).into_iter();
    let found: Vec<_> = found.map(|c| (c.unit, c.kind)).collect();
    assert_eq!(found, [(unit.to_string(), kind)]);
    let start = CenterTurn::Start {
        connection: "a".into(),
        after: None,
    };
    assert_eq!(center_turn(events, "p", 1000), start);
}

#[test]
fn a_stuck_unit_reaches_the_center() -> R {
    let (_dir, mut core, plan) = setup("stuck", UNIT)?;
    moves(&mut core, &[InList, Running, Stuck])?;
    reaches(&core, &plan, "U-1", CaseKind::Stuck);
    Ok(())
}

#[test]
fn an_executor_question_of_a_running_unit_reaches_the_center() -> R {
    let (_dir, mut core, plan) = setup("question", UNIT)?;
    moves(&mut core, &[InList, Running])?;
    let data = json!({"session": "1", "questions": []});
    core.record(draft_in("p", "executor_question", Role::Executor, Some("U-1"), data))?;
    reaches(&core, &plan, "U-1", CaseKind::Question);
    Ok(())
}

#[test]
fn an_owner_answer_for_a_waiting_unit_reaches_the_center() -> R {
    let (_dir, mut core, plan) = setup("answered", UNIT)?;
    moves(&mut core, &[InList, Running])?;
    // The events that `centerask::apply_ask` and `inbox::answered_event` write.
    let ask = json!({"outcome": "ask"});
    core.record(draft_in("p", "center_decision", Role::Program, Some("U-1"), ask))?;
    moves(&mut core, &[WaitsAnswer])?;
    assert!(open_cases(core.events_after(0), "p", &plan).is_empty());
    let answer = json!({"unit_to_release": "U-1"});
    core.record(draft_in(KAPEL_WIDE, "inbox_item_answered", Role::Owner, None, answer))?;
    reaches(&core, &plan, "U-1", CaseKind::Answered);
    Ok(())
}

#[test]
fn a_plan_item_of_an_owner_remark_reaches_the_center() -> R {
    let (_dir, mut core, plan) = setup("remark", "")?;
    let data = json!({"id": "1", "text": "broke", "version": null});
    core.record(draft_in("p", "owner_remark", Role::Owner, None, data))?;
    let remarks = [Remark {
        id: "1".into(),
        text: "broke".into(),
    }];
    let new = OwnerItem {
        base: "remark-1",
        title: "broke",
        view: true,
        parent: Parent::Remark("1"),
        remarks: &remarks,
    };
    record_owner_item(&mut core, &plan, "p", new, Role::Program).map_err(|e| format!("{e:?}"))?;
    reaches(&core, &plan, "remark-1", CaseKind::Uncomposed);
    let events = core.events_after(0);
    let added = events.last().map(|r| r.event().seq);
    let found = open_cases(events, "p", &plan).first().map(|c| c.seq);
    assert_eq!(found, added);
    Ok(())
}
