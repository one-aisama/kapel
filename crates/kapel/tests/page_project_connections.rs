//! Connections are added to a served core and a project's listing is changed; a later unit runs on the new primary (R-140).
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
use std::os::unix::fs::PermissionsExt;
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

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The stand-in claude: on a user message writes the config folder it sees to `$0.seen`, whole at once since
/// several sessions write it, and answers with an init, without a result: its session does not end.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s' "$CLAUDE_CONFIG_DIR" > "$0.seen.$$" && mv "$0.seen.$$" "$0.seen"
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"h-1","model":"m1","capabilities":[]}'
done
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
    let git = |args: &[&str]| -> R {
        let who = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let status = Command::new("git").arg("-C").arg(&repo).args(who).args(args).status()?;
        assert!(status.success(), "git {args:?}");
        Ok(())
    };
    git(&["init", "-q", "-b", "main"])?;
    let claude = dir.join("claude");
    // This binary has one test: no other thread starts a process while the script is open for writing.
    std::fs::write(&claude, CLAUDE)?;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))?;
    let logins = ["first", "second", "third"];
    let folder = |login: &str| dir.join("logins").join(login).display().to_string();
    let mut config_text = "usage_assumed_percent = 10\n[connection_dirs]\n".to_string();
    for login in logins {
        config_text += &format!("{login} = '{}'\n", folder(login));
    }
    let options = || ServeOptions {
        project: repo.clone(),
        config_text: config_text.clone(),
        claude: claude.display().to_string(),
    };

    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    // The plan holds no unit yet: no session is started before the listing is changed.
    let driver = build_driver(&mut core, options())?;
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
    set(["second", "foreign"], "foreign")?;
    let changed = set(["second", "third"], "third")?;

    stop.store(true, SeqCst);
    served.join().map_err(|_| "server thread panicked")??;
    let mut core = Core::open(&journal)?;
    let events = core.events_after(0);
    let record = events.iter().map(|r| r.event()).rfind(|e| e.kind == CONNECTIONS_SET);
    let record = record.ok_or("no record of the listing")?;
    assert_eq!(
        (record.who.role, record.project.as_str(), Some(record.seq)),
        (Role::Owner, "sample", changed.seq)
    );
    let listed = project_connections("sample", events).ok_or("no connections")?;
    assert_eq!(listed.order(), ["third", "second"]);

    // The plan gets its unit only now, so it is given out after the change.
    std::fs::write(repo.join("plan.toml"), PLAN)?;
    git(&["add", "-A"])?;
    git(&["commit", "-q", "-m", "start"])?;
    let mut driver = build_driver(&mut core, options())?;
    let mut turns = Vec::new();
    wait_for("the session of the unit", || {
        turns.push(format!("{:?}", driver.turn(&mut core)));
        // Another session, a sub-center's, can show its init before the unit's session is even recorded.
        let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let mut created = events
            .iter()
            .filter(|e| e.kind == "session_created" && e.unit.as_deref() == Some("U-1"));
        created.any(|c| {
            events
                .iter()
                .any(|e| e.kind == "session_init" && e.who.session == c.who.session)
        })
    })
    .map_err(|e| format!("{e}; last turn: {:?}", turns.last()))?;
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let created = events
        .iter()
        .find(|e| e.kind == "session_created" && e.unit.as_deref() == Some("U-1"));
    let session = &created.ok_or("no session of the unit")?.who.session;
    let of_session: Vec<_> = events
        .iter()
        .filter(|e| session.is_some() && e.who.session == *session)
        .collect();
    assert!(of_session.iter().any(|e| e.kind == "session_init"), "{of_session:#?}");
    for event in of_session {
        let named = event.data.as_ref().map(|d| &d["connection"]);
        assert_eq!(named.and_then(|name| name.as_str()), Some("third"), "{event:?}");
    }
    assert_eq!(std::fs::read_to_string(dir.join("claude.seen"))?, folder("third"));
    Ok(())
}
