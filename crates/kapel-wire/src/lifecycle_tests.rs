//! Tests: an archived project is stopped but stays readable, and works again after the return (R-134).

use crate::buildloop::tests::{PLAN, StandIn};
use crate::buildloop::{Signal, StepOutcome, step};
use crate::giveout::GiveOutInputs;
use crate::pick::LoopContext;
use crate::projectlife::{archive_project, return_project};
use crate::testdir::TestDir;
use kapel_core::core::Core;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::{State, Who, read_all};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{UsageReading, parse_plan, ready_units};
use kapel_project::card::{ProjectKind, register};
use kapel_project::registry::registration_event;
use kapel_runs::list::{Run, RunList};
use kapel_runs::run::{ProjectId, Requirements, RunId, RunKind};
use kapel_sessions::{Registry, SessionState, created_event};
use std::collections::HashMap;

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[test]
fn an_archive_stops_the_project_and_keeps_it_readable_until_the_return() -> Fallible {
    let dir = TestDir::new("lifecycle", "archive")?;
    let path = dir.join("journal.jsonl");
    let mut core = Core::open(&path)?;
    let owner = || Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    };
    let element = Element {
        id: "a".into(),
        kind: ElementKind::Guard,
        class: Class::Quality,
        topic: Topic::Other,
        enabled: true,
        text: "x".into(),
    };
    let package = Package {
        version: Version(1),
        elements: vec![element],
        docs: vec![],
    };
    let card = register(1, "demo", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
    core.record(registration_event(&card, owner())?)?;
    // U-2 depends on nothing, so it stays ready while U-1 is at work.
    let second = "[[unit]]\nid = \"U-2\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"b.rs\"]\nsize = 50\n\
         check = \"cargo test\"\nwhat = \"w\"\n";
    let plan_path = dir.join("plan.toml");
    std::fs::write(&plan_path, format!("{PLAN}\n{second}"))?;
    let read_plan = || -> Fallible<_> {
        let text = std::fs::read_to_string(&plan_path)?;
        Ok(parse_plan(&text).map_err(|e| format!("{e:?}"))?)
    };
    let plan = read_plan()?;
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
    let next = |core: &mut Core| -> Fallible<Vec<StepOutcome>> {
        let reading = UsageReading { percent: 10 };
        let done = step(core, &ctx, &mut StandIn(None), reading, Signal::Next);
        Ok(done.map_err(|e| format!("{e:?}"))?)
    };
    let started = |unit: &str, run| StepOutcome::Started {
        unit: unit.into(),
        run: RunId(run),
    };
    assert_eq!(next(&mut core)?, [started("U-1", 1)]);
    let sessions = Registry::from_events(core.events_after(0));
    let session = sessions.get("S-1").ok_or("no session")?.record.clone();
    let mut init = created_event(&session, "demo");
    init.kind = "session_init".into();
    let seq = core.next_seq()?;
    core.append(init.into_event(seq))?;
    let session_state = |core: &Core| {
        Registry::from_events(core.events_after(0))
            .get("S-1")
            .and_then(|e| e.state)
    };
    assert_eq!(session_state(&core), Some(SessionState::Working));
    let mut list = RunList::default();
    list.enqueue(Run {
        id: RunId(9),
        project: ProjectId("demo".into()),
        kind: RunKind::Short,
        requirements: Requirements::default(),
        enqueued_at: 1,
    });
    let statuses = |core: &Core| -> HashMap<String, UnitStatus> {
        let state = State::from_events(core.events_after(0));
        let units = plan.units.iter();
        units
            .filter_map(|u| Some((u.id.clone(), state.status_in("demo", &u.id)?)))
            .collect()
    };
    let statuses_before = statuses(&core);
    assert_eq!(ready_units(&plan, &statuses_before), ["U-2"]);
    let before = read_all(&path)?.events;

    let done = archive_project(&mut core, &mut list, "demo", owner())?;

    assert_eq!(done.closed_sessions, ["S-1"]);
    assert_eq!(session_state(&core), Some(SessionState::Dropped));
    assert_eq!(done.left_runs, [RunId(9)]);
    assert!(list.runs().is_empty());
    let after = read_all(&path)?.events;
    assert_eq!(after.get(..before.len()), Some(before.as_slice()));
    assert_eq!(read_plan()?, plan);
    assert_eq!(statuses(&core), statuses_before);
    assert_eq!(ready_units(&plan, &statuses(&core)), ["U-2"]);
    assert_eq!(next(&mut core)?, [StepOutcome::Idle]);
    assert_eq!(read_all(&path)?.events, after);

    return_project(&mut core, "demo", owner())?;
    // The number of the cancelled run is not used again.
    assert_eq!(next(&mut core)?, [started("U-2", 10)]);
    Ok(())
}
