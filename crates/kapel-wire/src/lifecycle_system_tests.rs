//! Tests: the system of a project and the life cycle of a system, end to end on a real journal (R-135, R-136).

use crate::buildloop::tests::{PLAN, StandIn};
use crate::buildloop::{Signal, StepOutcome, step};
use crate::giveout::GiveOutInputs;
use crate::pick::LoopContext;
use crate::projectlife::switch_project_system;
use crate::status::record_move_in;
use crate::systemlife::{archive_system, system_history};
use crate::systemword::{Asked, LiveError, change_system, copy_system, create_system, systems_from_journal};
use crate::testdir::TestDir;
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::{Recorded, State, Who};
use kapel_metrics::settings::Settings;
use kapel_model::{Role, UnitStatus};
use kapel_plan::{MoveProof, UsageReading, parse_plan};
use kapel_project::card::{ProjectKind, register};
use kapel_project::projectsystem::SWITCHED;
use kapel_project::registry::registration_event;
use kapel_project::systemuse::system_of_unit;
use kapel_system::archive::ArchiveError;
use kapel_system::content::Part;
use kapel_system::edit::Edit;
use kapel_system::lifehistory::LifeWhat;
use kapel_system::record::Author;
use kapel_system::store::Origin;
use kapel_system::system::System;
use serde_json::json;

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn who(role: Role) -> Who {
    Who {
        role,
        session: Some("s7".into()),
        env: None,
        model: None,
    }
}

fn author() -> Fallible<Author> {
    Ok(Author::new(who(Role::Center)).map_err(|e| format!("{e:?}"))?)
}

fn asked(author: &Author) -> Asked<'_> {
    Asked {
        project: "kapel",
        actor: &Actor::Center,
        author,
    }
}

/// A journal with the systems "web" and "docs" and the project "shop" built by "web".
fn journal(dir: &TestDir) -> Fallible<Core> {
    let mut core = Core::open(&dir.join("j.jsonl"))?;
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
    for name in ["web", "docs"] {
        let rule = Part {
            id: "small".into(),
            description: "Keeps units small".into(),
            location: "rules/small".into(),
            body: format!("{name} rule"),
            roles: Vec::new(),
        };
        let system = System {
            name: name.into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![rule],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: package.clone(),
        };
        create_system(&mut core, asked(&author()?), system).map_err(|e| format!("{e:?}"))?;
    }
    let card = register(1, "shop", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
    core.record(registration_event(&card, who(Role::Owner))?)?;
    switch_project_system(&mut core, "shop", who(Role::Owner), "web")?;
    Ok(core)
}

#[test]
fn a_switch_leaves_the_unit_at_work_under_the_old_system() -> Fallible {
    let dir = TestDir::new("lifecycle-system", "switch")?;
    let mut core = journal(&dir)?;
    let second = "[[unit]]\nid = \"U-2\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = [\"b.rs\"]\nsize = 50\n\
                  check = \"cargo test\"\nwhat = \"w\"\n";
    let plan = parse_plan(&format!("{PLAN}\n{second}")).map_err(|e| format!("{e:?}"))?;
    let inputs = GiveOutInputs {
        base_tip: Some("abc".into()),
        env_version_checked: true,
        known_requirements: vec!["R-1".into()],
    };
    let ctx = LoopContext {
        plan: &plan,
        project: "shop",
        inputs: &inputs,
        settings: &Settings::default(),
        running_subcenters: &[],
        now_ms: 0,
    };
    let send = |core: &mut Core, signal| -> Fallible<Vec<StepOutcome>> {
        let reading = UsageReading { percent: 10 };
        let done = step(core, &ctx, &mut StandIn(None), reading, signal);
        Ok(done.map_err(|e| format!("{e:?}"))?)
    };
    let of = |core: &Core, unit| system_of_unit("shop", unit, core.events_after(0));
    let first = send(&mut core, Signal::Next)?;
    assert!(
        matches!(first.as_slice(), [StepOutcome::Started { unit, .. }] if unit == "U-1"),
        "{first:?}"
    );

    switch_project_system(&mut core, "shop", who(Role::Owner), "docs")?;
    assert_eq!(of(&core, "U-1").as_deref(), Some("web"));
    let author = author()?;
    let before = std::fs::read(dir.join("j.jsonl"))?;
    let got = archive_system(&mut core, "kapel", "web", &author);
    let at_work = ArchiveError::UnitsAtWork(vec!["shop/U-1".into()]);
    assert!(matches!(&got, Err(LiveError::Archive(e)) if *e == at_work), "{got:?}");
    assert_eq!(std::fs::read(dir.join("j.jsonl"))?, before);
    let next = send(&mut core, Signal::Next)?;
    assert!(
        matches!(next.as_slice(), [StepOutcome::Started { unit, .. }] if unit == "U-2"),
        "{next:?}"
    );
    assert_eq!(of(&core, "U-2").as_deref(), Some("docs"));

    let proof = MoveProof {
        merged: true,
        full_run_green: false,
    };
    for to in [UnitStatus::AtGate, UnitStatus::InMergeQueue, UnitStatus::Merged] {
        record_move_in(&mut core, "shop", "U-1", to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
    }
    let full = Signal::FullRun {
        unit: "U-1".into(),
        green: true,
    };
    send(&mut core, full)?;
    archive_system(&mut core, "kapel", "web", &author).map_err(|e| format!("{e:?}"))?;
    let reopened = Core::open(&dir.join("j.jsonl"))?;
    let status = State::from_events(reopened.events_after(0)).status_in("shop", "U-1");
    assert_eq!(status, Some(UnitStatus::Done));
    assert_eq!(of(&reopened, "U-1").as_deref(), Some("web"));
    let events = reopened.events_after(0).iter().map(Recorded::event);
    let switches: Vec<_> = events
        .filter(|e| e.kind == SWITCHED)
        .map(|e| (e.project.as_str(), e.who.role, e.data.clone()))
        .collect();
    let row = |system, from| ("shop", Role::Owner, Some(json!({"system": system, "from": from})));
    assert_eq!(switches, [row("web", None), row("docs", Some("web"))]);
    Ok(())
}

#[test]
fn a_used_system_is_copied_and_archived_only_after_the_switch() -> Fallible {
    let dir = TestDir::new("lifecycle-system", "life")?;
    let mut core = journal(&dir)?;
    let author = author()?;
    let edit = Edit::SetLogic("test first".into());
    change_system(&mut core, asked(&author), "web", &edit, "clearer").map_err(|e| format!("{e:?}"))?;

    let before = std::fs::read(dir.join("j.jsonl"))?;
    let got = archive_system(&mut core, "kapel", "web", &author);
    let in_use = ArchiveError::InUse(vec!["shop".into()]);
    assert!(matches!(&got, Err(LiveError::Archive(e)) if *e == in_use), "{got:?}");
    assert_eq!(std::fs::read(dir.join("j.jsonl"))?, before);

    copy_system(&mut core, asked(&author), "web", "shop-web").map_err(|e| format!("{e:?}"))?;
    switch_project_system(&mut core, "shop", who(Role::Owner), "docs")?;
    archive_system(&mut core, "kapel", "web", &author).map_err(|e| format!("{e:?}"))?;

    let reopened = Core::open(&dir.join("j.jsonl"))?;
    let store = systems_from_journal(reopened.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let source = store.get("web").ok_or("no source")?;
    let copy = store.get("shop-web").ok_or("no copy")?;
    // The archived source stays readable.
    assert!(source.is_archived() && !copy.is_archived());
    assert_eq!(source.system().logic, "test first");
    let mut same_parts = source.system().clone();
    same_parts.name = "shop-web".into();
    assert_eq!(copy.system(), &same_parts);
    let origin = Origin {
        system: "web".into(),
        version: source.system().version().0,
    };
    assert_eq!(copy.origin(), Some(&origin));

    let history = |name| -> Fallible<Vec<LifeWhat>> {
        let rows = system_history(&reopened, name).map_err(|e| format!("{e:?}"))?;
        Ok(rows.into_iter().map(|row| row.what).collect())
    };
    let changed = LifeWhat::Changed {
        version: origin.version,
        why: "clearer".into(),
    };
    let copied_to = LifeWhat::CopiedTo {
        system: "shop-web".into(),
    };
    assert_eq!(
        history("web")?,
        [LifeWhat::Created, changed, copied_to, LifeWhat::Archived]
    );
    let copied_from = LifeWhat::CopiedFrom {
        system: origin.system,
        version: origin.version,
    };
    assert_eq!(history("shop-web")?, [copied_from]);
    Ok(())
}
