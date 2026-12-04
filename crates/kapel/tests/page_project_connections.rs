//! Connections of two harnesses are added to a served core and a project's listing is changed through its socket (R-140).
#![cfg(target_os = "linux")]

use kapel::drive::serve_loop;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, Link, Page, Query};
use kapel_model::Role;
use kapel_project::connections::{CONNECTIONS_SET, project_connections};
use kapel_system::connection::Connection;
use kapel_system::envlink::{LinkKind, link_event};
use kapel_wire::connectionlife::add_connection;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// A generous upper limit for a loaded machine: every wait ends as soon as its event arrives.
const LIMIT: Duration = Duration::from_secs(120);

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

/// A temp folder that is removed on drop, also after a failed assert.
struct TestDir(PathBuf);

impl Drop for TestDir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) -> R {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > LIMIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
fn four_connections_are_offered_and_the_owner_changes_the_listing_of_a_project() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-listing-{}", std::process::id()));
    let _removed = TestDir(dir.clone());
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", "wave = 1\n"),
        ("reqs.md", "### R-001 One\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());

    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        // The plan holds no unit: no session is started.
        claude: "true".into(),
    };
    let driver = build_driver(&mut core, options)?;
    // The socket refuses a harness that cannot be connected yet: the second harness is recorded directly.
    let foreign = Connection {
        name: "foreign".into(),
        harness: "other".into(),
        login: "work".into(),
        device: "local".into(),
    };
    add_connection(&mut core, &foreign)?;
    core.record(link_event(LinkKind::Connected, "other"))?;
    let live = pages(Some(&driver));
    let stop = Arc::new(AtomicBool::new(false));
    let (path, stopped) = (socket.clone(), stop.clone());
    let every = Duration::from_millis(20);
    let served = std::thread::spawn(move || serve_loop(core, &path, stopped, every, Some(driver), live));

    let mut link = CoreLink::new(socket, LIMIT);
    // The socket appears only once the serving thread has bound it.
    wait_for("the socket", || link.page(&Query::Notifications).is_ok())?;
    let logins = ["first", "second", "third"];
    for login in logins {
        link.act(&Action::AddConnection {
            name: login.into(),
            harness: "claude_code".into(),
            login: login.into(),
            device: "local".into(),
        })
        .map_err(|e| format!("{e:?}"))?;
    }
    let offered = match link.page(&Query::NewProjectChoices) {
        Ok(Page::NewProjectChoices(offered)) => offered,
        other => return Err(format!("no choices page: {other:?}").into()),
    };
    let mut names: Vec<&str> = offered.connections.iter().map(|row| row.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["first", "foreign", "second", "third"]);
    let mut set = |connections: [&str; 2], primary: &str| {
        link.act(&Action::SetProjectConnections {
            project: "sample".into(),
            connections: connections.map(String::from).to_vec(),
            primary: primary.into(),
        })
        .map_err(|e| format!("{e:?}"))
    };
    set(["first", "second"], "first")?;
    let changed = set(["second", "foreign"], "foreign")?;

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let core = Core::open(&journal)?;
    let events = core.events_after(0);
    let record = events.iter().map(|r| r.event()).rfind(|e| e.kind == CONNECTIONS_SET);
    let record = record.ok_or("no record of the listing")?;
    assert_eq!(
        (record.who.role, record.project.as_str(), Some(record.seq)),
        (Role::Owner, "sample", changed.seq)
    );
    let listed = project_connections("sample", events).ok_or("no connections")?;
    assert_eq!(listed.order(), ["foreign", "second"]);
    Ok(())
}
