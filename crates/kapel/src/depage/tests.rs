//! Tests of the Skeleton step with a busy limiter and with too new dependencies (R-110, R-125).

use crate::gatenotice;
use crate::host::Host;
use crate::stepkeeper::StepKeeper;
use crate::wire_skeleton::tests::commit_skeleton;
use crate::wire_steps::tests::{Dir, who};
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_journal::Who;
use kapel_link::Reply;
use kapel_model::Role;
use kapel_pages::{answer::answer, live::Live};
use kapel_project::steplog::{progress, step_event};
use kapel_project::template::Step;
use kapel_runs::local::Limiter;
use kapel_system::record::Author;
use kapel_system::system::System;
use kapel_wire::inbox::{WaitingItem, waiting_from_events};
use kapel_wire::projectlife::switch_project_system;
use kapel_wire::systemword::{Asked, create_system};
use std::time::Duration;

struct NoLive;

impl Live for NoLive {}

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// A lock file of these registry packages: one the gate installs nothing for.
fn locked(packages: &[(&str, &str)]) -> String {
    let package = |(name, version): &(&str, &str)| {
        format!("[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"registry+x\"\n")
    };
    packages.iter().map(package).collect()
}

const SCRIPT: &str = include_str!("../../../../templates/default-system/checks/dependency_age.sh");

/// A core of the project "demo" whose next step is the Skeleton step.
fn at_skeleton(dir: &Dir) -> Result<Core, Box<dyn std::error::Error>> {
    let mut core = Core::open(&dir.0.join(".git/keeper.jsonl"))?;
    for recorded in dir.events()? {
        core.record(recorded.event().clone())?;
    }
    for step in Step::all().into_iter().take_while(|step| *step != Step::Skeleton) {
        core.record(step_event("demo", step, who()))?;
    }
    Ok(core)
}

/// Gives the project a system whose one skeleton check is `script`.
fn with_check(core: &mut Core, script: String) -> Outcome {
    let as_role = |role| Who {
        role,
        session: Some("s7".into()),
        env: None,
        model: None,
    };
    let author = Author::new(as_role(Role::Center)).map_err(|e| format!("{e:?}"))?;
    let asked = Asked {
        project: "demo",
        actor: &Actor::Center,
        author: &author,
    };
    let check = Element {
        id: "age".into(),
        kind: ElementKind::Check,
        class: Class::Security,
        topic: Topic::Other,
        enabled: true,
        text: script,
    };
    let system = System {
        name: "aged".into(),
        logic: "build in steps".into(),
        steps: vec![],
        rules: vec![],
        utilities: vec![],
        hooks: vec![],
        watchers: vec![],
        counters: vec![],
        plan_template: "template".into(),
        package: Package {
            version: Version(1),
            elements: vec![check],
            docs: vec![],
        },
    };
    create_system(core, asked, system).map_err(|e| format!("{e:?}"))?;
    switch_project_system(core, "demo", as_role(Role::Owner), "aged").map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// Ends a turn of the session and advances until no attempt runs.
fn turn(keeper: &mut StepKeeper, core: &mut Core, host: &Host) -> Result<Option<Step>, String> {
    keeper.turn_ended("creation-1");
    settle(keeper, core, host)
}

fn settle(keeper: &mut StepKeeper, core: &mut Core, host: &Host) -> Result<Option<Step>, String> {
    keeper.advance(core, "demo", host)?;
    while keeper.running() {
        std::thread::sleep(Duration::from_millis(10));
        keeper.advance(core, "demo", host)?;
    }
    Ok(progress("demo", core.events_after(0)).next())
}

fn choose(core: &mut Core, item: &WaitingItem, index: u32) -> Outcome {
    let text = ["Accept these versions for this project", "Pick older versions"][usize::try_from(index)?];
    let reply = Reply::Choice {
        index,
        text: text.into(),
    };
    answer(core, &mut NoLive, &format!("inbox/{}", item.id), &reply, 1).map_err(|e| format!("{e:?}"))?;
    Ok(())
}

#[test]
fn a_busy_limiter_is_a_wait_that_sends_the_session_nothing() -> Outcome {
    let dir = Dir::new("depage-busy")?;
    commit_skeleton(&dir.0, ["true", "true", "true"])?;
    let mut core = at_skeleton(&dir)?;
    let free = dir.0.join("free");
    let script = format!("test -f '{}' || exit 78; exec \"$0\" \"$@\"", free.display());
    let limiter = Limiter {
        prefix: vec!["sh".into(), "-c".into(), script],
        ..Limiter::default()
    };
    let host = Host::new()?;
    let mut keeper = StepKeeper::new(dir.0.clone(), "claude".into(), limiter);
    for _ in 0..3 {
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
        assert_eq!(settle(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
        assert_eq!(keeper.mail("creation-1"), Vec::<String>::new());
    }
    assert!(gatenotice::busy_since(&core, "demo", "skeleton", "Skeleton").is_some());
    std::fs::write(&free, "")?;
    assert_ne!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    Ok(())
}

/// The keeper of a project whose lock file holds a version published just now.
fn aged(tag: &str) -> Result<(Dir, Core, Host, StepKeeper), Box<dyn std::error::Error>> {
    let dir = Dir::new(tag)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    std::fs::write(dir.0.join("list.txt"), format!("fresh|2.0.0|{now}\nold|1.0.0|1\n"))?;
    std::fs::write(dir.0.join("Cargo.lock"), locked(&[("fresh", "2.0.0")]))?;
    commit_skeleton(&dir.0, ["true", "true", "true"])?;
    let mut core = at_skeleton(&dir)?;
    let script = format!("#kapel step: skeleton\nexport KAPEL_REGISTRY_LIST=list.txt\n{SCRIPT}");
    with_check(&mut core, script)?;
    let keeper = StepKeeper::new(dir.0.clone(), "claude".into(), Limiter::default());
    Ok((dir, core, Host::new()?, keeper))
}

#[test]
fn accepted_versions_pass_the_step_that_runs_again_and_the_item_is_the_only_one() -> Outcome {
    let (_dir, mut core, host, mut keeper) = aged("depage-accept")?;
    for _ in 0..2 {
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    }
    let waiting = waiting_from_events(core.events_after(0));
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    let item = &waiting[0];
    assert_eq!(item.kind, "security_loosening");
    assert!(item.title.contains("newer than 7 days:\nfresh 2.0.0"), "{}", item.title);
    let added = core.events_after(0).iter().map(|r| r.event());
    let data = added
        .filter(|e| e.kind == "inbox_item_added")
        .find_map(|e| e.data.clone())
        .ok_or("no item")?;
    assert_eq!(
        data["options"],
        serde_json::json!(["Accept these versions for this project", "Pick older versions"])
    );
    let mail = keeper.mail("creation-1");
    assert!(mail.iter().all(|text| !text.contains("fresh")), "{mail:?}");
    choose(&mut core, item, 0)?;
    assert_ne!(settle(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    gatenotice::withdraw_cleared(&mut core, "demo");
    assert!(
        waiting_from_events(core.events_after(0))
            .iter()
            .all(|w| !w.id.starts_with("depage/"))
    );
    Ok(())
}

#[test]
fn older_versions_are_asked_of_the_session_once_and_tried_after_its_edit() -> Outcome {
    let (dir, mut core, host, mut keeper) = aged("depage-older")?;
    assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    let waiting = waiting_from_events(core.events_after(0));
    choose(&mut core, &waiting[0], 1)?;
    for _ in 0..2 {
        assert_eq!(settle(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
        assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    }
    let mail = keeper.mail("creation-1");
    let asked: Vec<_> = mail.iter().filter(|text| text.contains("fresh 2.0.0")).collect();
    assert_eq!(asked.len(), 1, "{mail:?}");
    assert!(asked[0].contains("at least 7 days old"));
    assert!(waiting_from_events(core.events_after(0)).is_empty());
    std::fs::write(dir.0.join("Cargo.lock"), locked(&[("old", "1.0.0")]))?;
    assert_ne!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    Ok(())
}

#[test]
fn a_finding_that_is_not_about_age_keeps_the_gate_item_and_is_not_offered() -> Outcome {
    let (dir, mut core, host, mut keeper) = aged("depage-other")?;
    let packages = [("fresh", "2.0.0"), ("gone", "3.0.0")];
    std::fs::write(dir.0.join("Cargo.lock"), locked(&packages))?;
    assert_eq!(turn(&mut keeper, &mut core, &host)?, Some(Step::Skeleton));
    let waiting = waiting_from_events(core.events_after(0));
    let ids: Vec<_> = waiting.iter().map(|w| w.id.split('/').next()).collect();
    assert_eq!(ids, [Some("gate"), Some("depage")], "{waiting:?}");
    assert!(!waiting[1].title.contains("gone"));
    Ok(())
}

#[test]
fn the_script_skips_exactly_the_accepted_pairs() -> Outcome {
    let dir = Dir::new("depage-script")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let list = format!("fresh|2.0.0|{now}\nfresh|2.0.1|{now}\nnewest|1.0|{now}\n");
    std::fs::write(dir.0.join("list.txt"), list)?;
    std::fs::write(
        dir.0.join("requirements.txt"),
        "fresh==2.0.0\nfresh==2.0.1\nnewest==1.0\ngone==1.0\n",
    )?;
    let out = std::process::Command::new("bash")
        .args(["-c", SCRIPT])
        .current_dir(&dir.0)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("KAPEL_REGISTRY_LIST", "list.txt")
        .env("KAPEL_ACCEPTED_DEPENDENCIES", "fresh@2.0.0 newest@1 gone@1.0")
        .output()?;
    let out_text = String::from_utf8(out.stdout)?;
    let findings: Vec<_> = out_text.lines().filter(|line| line.starts_with("finding:")).collect();
    assert_eq!(
        findings,
        [
            "finding: ./requirements.txt:2 | fresh 2.0.1 is newer than 7 days",
            "finding: ./requirements.txt:3 | newest 1.0 is newer than 7 days",
            "finding: ./requirements.txt:4 | gone 1.0 is not in the registry list",
        ]
    );
    Ok(())
}
