//! A view change without the owner's yes through the journal makes no baseline and one inbox item (R-046, R-028).
#![cfg(target_os = "linux")]

use kapel::host::{Host, Launching, Tag};
use kapel::stepkeeper::StepKeeper;
use kapel::structurestale::stale;
use kapel::wire_register::register_event;
use kapel_core::core::Core;
use kapel_journal::{Event, Who};
use kapel_model::Role;
use kapel_plan::parse_plan;
use kapel_project::baselinelog::entries;
use kapel_project::card::ProjectKind;
use kapel_project::steplog::step_event;
use kapel_project::template::Step;
use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef};
use kapel_wire::viewchange::{record_request, record_retelling, view_record};
use kapel_wire::viewimpact::apply_view;
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = "name = \"demo\"\nplan = \"plan.toml\"\nrequirements = \"reqs.md\"\nmain_branch = \"main\"\nunits_folder = \"units\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\nroles.executor = { model = \"m1\", effort = \"low\" }\nroles.reviewer = { model = \"m1\", effort = \"low\" }\n";
const PLAN: &str = "wave = 1\n[[item]]\nid = \"P-001\"\ntitle = \"t\"\nwave = 1\nparent = [\"R-001\"]\n";
const REQS: &str = "### R-001 One\n- What: a thing\n- Check: test: it\n- Source: notes\n- Origin: ORIGIN\n";
/// The stand-in claude: passes every review and keeps what it is told in the file `said` beside it.
const CLAUDE: &str = "#!/bin/sh\nwhile read -r line; do\ncase \"$line\" in *'\"type\":\"user\"'*) ;; *) continue ;; esac\nprintf '%s\\n' \"$line\" >> \"$(dirname \"$0\")/said\"\nprintf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m1\",\"capabilities\":[]}'\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"s\",\"result\":\"VERDICT: pass\"}'\ndone\n";

fn who() -> Who {
    Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    }
}

/// A project with all template steps done (baseline 1 of the old text), the requirements changed, the keeper and a
/// creation session open on the stand-in claude.
fn start(tag: &str, origin: &str) -> Result<(PathBuf, Core, StepKeeper, Host), Box<dyn std::error::Error>> {
    let dir = std::env::temp_dir().join(format!("kapel-view-rebaseline-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("proj/.kapel"))?;
    let claude = dir.join("claude");
    std::fs::write(&claude, CLAUDE)?;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(dir.join("proj/.kapel/project.toml"), PROJECT)?;
    std::fs::write(dir.join("proj/plan.toml"), PLAN)?;
    let old = REQS.replace("ORIGIN", origin);
    std::fs::write(dir.join("proj/reqs.md"), old.replace("a thing", "a better thing"))?;
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    core.record(
        register_event(&[], "demo", ProjectKind::New, who())?
            .ok_or("registered")?
            .1,
    )?;
    for step in Step::all() {
        let mut event = step_event("demo", step, who());
        if step == Step::BaseVersion {
            let sha = format!("{:x}", Sha256::digest(&old));
            event.data = Some(serde_json::json!({ "step": step, "baseline": 1, "requirements_sha256": sha }));
        }
        core.record(event)?;
    }
    let new = NewSession {
        device: "local".into(),
        folder: dir.display().to_string(),
        role: Role::Center,
        model: "m1".into(),
        effort: Effort::Low,
        permissions: Permissions::Default,
        started_by: None,
    };
    let system = SystemRef {
        name: "demo".into(),
        package_version: "1".into(),
    };
    let record = SessionRecord::new(new, system, "creation-1".into())?;
    let host = Host::new()?;
    host.launch(Launching {
        folder: None,
        tag: Tag {
            record,
            unit: String::new(),
        },
        program: claude.display().to_string(),
        args: Vec::new(),
        hooks: Vec::new(),
        rule: Box::new(|_| None),
        prompt: "go".into(),
        pin: None,
        notes: Default::default(),
    })?;
    let keeper = StepKeeper::new(dir.join("proj"), claude.display().to_string(), Default::default());
    Ok((dir, core, keeper, host))
}

/// Advances the keeper until `done` holds or a minute has passed.
fn drive(keeper: &mut StepKeeper, core: &mut Core, host: &Host, done: impl Fn(&Core) -> bool) -> R {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(core) {
        assert!(Instant::now() < end, "timed out");
        keeper.advance(core, "demo", host)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn count(core: &Core, kind: &str) -> usize {
    core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
}

#[test]
fn a_view_change_without_the_owners_yes_makes_no_baseline_and_one_inbox_item() -> R {
    let (dir, mut core, mut keeper, host) = start("no", "owner's view")?;
    let id = record_request(&mut core, "demo", "text").map_err(|e| format!("{e:?}"))?;
    record_retelling(&mut core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
    let data = Some(serde_json::json!({ "id": id }));
    let impact = Event {
        kind: "view_impact".into(),
        data,
        ..step_event("demo", Step::BaseVersion, who())
    };
    core.record(impact)?;
    // The retelling raised its own question; the keeper adds the one on R-001 and no more.
    drive(&mut keeper, &mut core, &host, |core| {
        count(core, "inbox_item_added") == 2
    })?;
    for _ in 0..10 {
        keeper.advance(&mut core, "demo", &host)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        (
            entries("demo", core.events_after(0)).len(),
            count(&core, "inbox_item_added")
        ),
        (1, 2)
    );
    drop(host);
    drop(std::fs::remove_dir_all(&dir));
    Ok(())
}

#[test]
fn a_confirmed_view_makes_baseline_two_and_the_structure_follows_it() -> R {
    let (dir, mut core, mut keeper, host) = start("yes", "derived")?;
    let id = record_request(&mut core, "demo", "text").map_err(|e| format!("{e:?}"))?;
    record_retelling(&mut core, "demo", &id, "told", &[1]).map_err(|e| format!("{e:?}"))?;
    let record = view_record(core.events_after(0), "demo", &id).ok_or("no record")?;
    let word = OwnerWord {
        kind: WordKind::View,
        text: "yes".into(),
        subject: Subject {
            project: "demo".into(),
            target: record.target(),
        },
        at_ms: 1,
        verdict: Some(Verdict::Yes),
        reason: None,
        plan_change: None,
    };
    record_word(&mut core, &word)?;
    keeper.turn_ended("creation-1");
    let plan = parse_plan(PLAN).map_err(|e| format!("{e:?}"))?;
    apply_view(&mut core, "demo", &plan, &id).map_err(|e| format!("{e:?}"))?;
    drive(&mut keeper, &mut core, &host, |core| count(core, "baseline_made") == 1)?;
    let made = entries("demo", core.events_after(0)).pop().ok_or("no baseline")?;
    assert_eq!((made.number, made.why.as_str()), (2, "view change view-1"));
    assert!(count(&core, "session_created") >= 1 && count(&core, "session_result") >= 1);
    let diagram = "text = \"d\"\nbaseline = 2";
    let structure = format!("[system_in_environment]\n{diagram}\n[major_parts]\n{diagram}");
    std::fs::create_dir_all(dir.join("proj/.kapel/template"))?;
    std::fs::write(dir.join("proj/.kapel/template/structure.toml"), structure)?;
    drive(&mut keeper, &mut core, &host, |core| {
        count(core, "structure_updated") == 1
    })?;
    assert_eq!(stale("demo", core.events_after(0)), None);
    let said = |_: &Core| std::fs::read_to_string(dir.join("said")).is_ok_and(|said| said.contains("changed: R-001"));
    drive(&mut keeper, &mut core, &host, said)?;
    drop(host);
    drop(std::fs::remove_dir_all(&dir));
    Ok(())
}
