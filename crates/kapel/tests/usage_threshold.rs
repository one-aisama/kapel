//! The usage threshold of a served project stops give-out or hands the work over, and tells the owner (R-039).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::core::Core;
use kapel_journal::{Event, KAPEL_WIDE};
use kapel_link::{Page, Query};
use kapel_system::connection::{Connection, added_event};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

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

/// The stand-in claude: reads until its input ends.
const CLAUDE: &str = "#!/bin/sh\ncat > /dev/null\n";

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn event(project: &str, kind: &str, role: &str, data: Value) -> Result<Event, serde_json::Error> {
    serde_json::from_value(json!({"seq": 0, "kind": kind, "project": project, "who": {"role": role}, "data": data}))
}

/// Serves a project that lists "main" (primary, its limit reached) and "spare" on another login, with
/// `action` set for its system, and turns the driver until an event of `awaited` is journaled and a few
/// turns more. Gives the journaled events and the titles of the Notifications page.
fn served(action: Option<&str>, awaited: &str) -> Result<(Vec<Event>, Vec<String>), Box<dyn std::error::Error>> {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-usage-threshold-{awaited}-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    let commit = "git init -q -b main && git add -A && \
        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start";
    assert!(
        Command::new("sh")
            .args(["-c", commit])
            .current_dir(&repo)
            .status()?
            .success()
    );
    let claude = dir.0.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    for (name, login) in [("main", "work"), ("spare", "other")] {
        core.record(added_event(&Connection {
            name: name.into(),
            harness: "claude_code".into(),
            login: login.into(),
            device: "local".into(),
        }))?;
    }
    let listing = json!({"connections": ["main", "spare"], "primary": "main"});
    core.record(event("sample", "project_connections_set", "owner", listing)?)?;
    if let Some(action) = action {
        let switched = json!({"system": "web"});
        core.record(event("sample", "project_system_switched", "owner", switched)?)?;
        let set = json!({"system": "web", "action": action});
        core.record(event(KAPEL_WIDE, "system_usage_action_set", "owner", set)?)?;
    }
    let limit = json!({"connection": "main", "kind": "five_hour", "status": "rejected", "resets_at": u64::MAX});
    core.record(event("sample", "rate_limit", "program", limit)?)?;

    let seen = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == awaited);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut turns = Vec::new();
    let mut more = 5;
    while more > 0 && Instant::now() < deadline {
        turns.push(format!("{:?}", driver.turn(&mut core)));
        more -= u32::from(seen(&core));
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<Event> = core.events_after(0).iter().map(|r| r.event().clone()).collect();
    assert!(seen(&core), "journal: {events:#?}\nturns: {turns:#?}");
    let page = pages(Some(&driver)).page(&mut core, &Query::Notifications);
    let Ok(Page::Notifications(items)) = page else {
        return Err(format!("no notifications page: {page:?}").into());
    };
    let titles = items.into_iter().filter(|item| item.project == "sample");
    Ok((events, titles.map(|item| item.title).collect()))
}

#[test]
fn a_reached_limit_stops_give_out_and_is_notified() -> R {
    let (events, titles) = served(None, "usage_stop")?;
    assert!(events.iter().all(|e| e.kind != "session_created"), "{events:#?}");
    assert_eq!(
        titles,
        ["Usage of connection main reached the threshold: no new work is given out"]
    );
    Ok(())
}

#[test]
fn a_system_that_hands_over_gives_the_unit_to_the_other_connection() -> R {
    let (events, titles) = served(Some("hand_over"), "session_created")?;
    let created = events.iter().filter(|e| e.kind == "session_created");
    let mut workers = created
        .filter_map(|e| e.data.as_ref())
        .filter(|d| d["role"] != "center");
    let data = workers.next().ok_or("no session")?;
    assert_eq!(
        (&data["role"], &data["connection"]),
        (&json!("executor"), &json!("spare"))
    );
    assert!(events.iter().all(|e| e.kind != "usage_stop"), "{events:#?}");
    assert_eq!(
        titles,
        ["Usage of connection main reached the threshold: work goes to another connection, or waits when none is free"]
    );
    Ok(())
}
