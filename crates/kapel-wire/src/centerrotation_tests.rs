//! Test of the central session hand-over when a connection reaches its limit (R-141).

use crate::centerhandover::{center_links, start_next_center};
use crate::centerturn::{CenterRef, CenterTurn, center_turn};
use crate::connectionlife::{add_connection, set_project_connections};
use crate::handovertext::handover_text;
use crate::session::{record_created, record_incoming, registry_of};
use crate::testdir::TestDir;
use kapel_claude::{Incoming, Turn};
use kapel_core::core::Core;
use kapel_env::package::{Package, Version};
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::{ProjectCard, ProjectKind, Registration};
use kapel_project::registry::registration_event;
use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SessionState, SystemRef, created_event};
use kapel_system::connection::Connection;

type R = Result<(), Box<dyn std::error::Error>>;

fn center(number: &str, connection: &str) -> SessionRecord {
    SessionRecord {
        number: number.into(),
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
        connection: Some(connection.into()),
    }
}

fn start(connection: &str, number: &str) -> CenterTurn {
    let after = number
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 1)
        .map(|n| (n - 1).to_string());
    CenterTurn::Start {
        connection: connection.into(),
        after: after.map(|number| CenterRef {
            connection: Some(if connection == "a" { "b" } else { "a" }.into()),
            number,
        }),
    }
}

fn limit(core: &mut Core, rec: &SessionRecord, resets_at: u64) -> R {
    let init = Incoming::Init {
        session_id: "s".into(),
        model: "m".into(),
        capabilities: vec![],
        version: String::new(),
    };
    let rejected = Incoming::Turn(Turn::RateLimit {
        kind: "five_hour".into(),
        status: "rejected".into(),
        resets_at: Some(resets_at),
        utilization_percent: None,
    });
    record_incoming(core, rec, "p", &init)?;
    record_incoming(core, rec, "p", &rejected)?;
    Ok(())
}

/// Registers project "p" with connections a and b, `primary` first in turn.
fn setup(core: &mut Core, primary: &str) -> R {
    for (name, login) in [("a", "work"), ("b", "home")] {
        let (harness, device) = ("claude_code".into(), "d1".into());
        let name = name.into();
        add_connection(
            core,
            &Connection {
                name,
                harness,
                login: login.into(),
                device,
            },
        )?;
    }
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
    set_project_connections(core, "p", owner, &["a".into(), "b".into()], primary)?;

    Ok(())
}

#[test]
fn center_moves_to_the_next_connection_on_a_limit_and_back_after_the_reset() -> R {
    let dir = TestDir::new("centerrotation", "rotate")?;
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    setup(&mut core, "a")?;

    let first = CenterTurn::Start {
        connection: "a".into(),
        after: None,
    };
    assert_eq!(center_turn(core.events_after(0), "p", 1000), first);
    start_next_center(&mut core, "p", &center("1", "a"), None)?;
    limit(&mut core, &center("1", "a"), 2000)?;
    assert_eq!(center_turn(core.events_after(0), "p", 1000), start("b", "2"));
    start_next_center(&mut core, "p", &center("2", "b"), Some("1"))?;

    let registry = registry_of(&core);
    let state = |n: &str| registry.get(n).and_then(|e| e.state);
    assert!(state("1").is_some_and(SessionState::is_terminal));
    assert!(state("2").is_none_or(|s| !s.is_terminal()));
    let open = registry.by_project_role("p", Role::Center).into_iter();
    assert_eq!(open.filter(|e| e.state.is_none_or(|s| !s.is_terminal())).count(), 1);
    assert_eq!(
        center_links(core.events_after(0), "p"),
        [("1".to_string(), "2".to_string())]
    );
    let text = handover_text(core.events_after(0), "p", "1").ok_or("no text")?;
    assert!(text.contains("Previous central session 1 ran on a"), "{text}");

    limit(&mut core, &center("2", "b"), 3000)?;
    let wait = CenterTurn::Wait { until: Some(2000) };
    assert_eq!(center_turn(core.events_after(0), "p", 1500), wait);
    assert_eq!(center_turn(core.events_after(0), "p", 2500), start("a", "3"));
    Ok(())
}

#[test]
fn a_placeholder_center_does_not_block_the_next_one() -> R {
    let dir = TestDir::new("centerrotation", "placeholder")?;
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    setup(&mut core, "b")?;
    record_created(&mut core, &center("main-p", "a"), "p")?;
    let first = CenterTurn::Start {
        connection: "b".into(),
        after: None,
    };
    assert_eq!(center_turn(core.events_after(0), "p", 1000), first);
    start_next_center(&mut core, "p", &center("1", "b"), None)?;
    let mut end = created_event(&center("1", "b"), "p");
    end.kind = "session_dropped".into();
    let event = end.into_event(core.next_seq()?);
    core.append(event)?;
    record_created(&mut core, &center("main-p-2", "a"), "p")?;
    start_next_center(&mut core, "p", &center("2", "b"), Some("1"))?;
    Ok(())
}
