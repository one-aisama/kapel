//! A remark and a declined version over the client link of `kapel serve --project`: only the remark adds a plan item (R-033, R-081).
#![cfg(unix)]

use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_link::{Action, Link, Page, Query, Reply};
use kapel_model::Role;
use kapel_wire::versions::{channels_from_journal, publish_version};
use kapel_wire::word::words_from_events;
use kapel_word::{Verdict, WordKind};
use serde_json::json;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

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

/// The stand-in claude: it tells its version and leaves every session without an answer.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
while read -r line; do :; done
"#;

/// Builds the temp project, whose plan is empty, and the stand-in programs of the device check; a child writes
/// the scripts, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" "$1/bin" && printf '%s' "$3" > "$1/bin/claude" &&
printf '#!/bin/sh\necho 1.0\n' > "$1/bin/bwrap" && cp "$1/bin/bwrap" "$1/bin/socat" && chmod +x "$1"/bin/* &&
mkdir "$1/kapel" && echo 'usage_assumed_percent = 10' > "$1/kapel/config.toml" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && echo 'wave = 1' > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// A generous upper limit for a loaded machine: every wait ends as soon as its event arrives.
const LIMIT: Duration = Duration::from_secs(120);

/// The served core, once started, and its temp folder; both go away also after a failed assert.
struct Served(Option<Child>, PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(core) = &mut self.0 {
            drop(core.kill());
            drop(core.wait());
        }
        drop(std::fs::remove_dir_all(&self.1));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) -> R {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > LIMIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[test]
fn a_remark_adds_a_plan_item_and_a_declined_version_adds_none() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-owner-remark-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).args([PROJECT, CLAUDE]);
    assert!(sh.status()?.success());
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let (repo, log) = (dir.join("repo"), dir.join("core.log"));
    let version = publish_version(&mut Core::open(&journal)?, "sample", "aaa", &[])?;
    let number = version.to_string();

    let mut path = dir.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let kapel = env!("CARGO_BIN_EXE_kapel");
    let mut serve = Command::new(kapel);
    serve.arg("serve").arg("--journal").arg(&journal);
    serve.arg("--socket").arg(&socket).arg("--project").arg(&repo);
    serve.env("PATH", path).env("HOME", &dir);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.stdout(Stdio::null()).stderr(std::fs::File::create(&log)?);
    let core = served.0.insert(serve.spawn()?);
    let read_log = || std::fs::read_to_string(&log).unwrap_or_default();

    let mut link = CoreLink::new(socket.clone(), LIMIT);
    let notification = format!("inbox/version-sample-{number}");
    let waiting = wait_for(
        "the version notification",
        || matches!(link.page(&Query::Notifications), Ok(Page::Notifications(n)) if n.iter().any(|n| n.id == notification)),
    );
    waiting.map_err(|e| format!("{e}; the core: {}", read_log()))?;

    let text = "Not like that:  the list \"jumps\"\n  after every refresh.";
    let remark = Action::Remark {
        project: "sample".into(),
        version: Some(number.clone()),
        text: text.into(),
    };
    let done = link.act(&remark);
    assert!(done.is_ok(), "{done:?}; the core: {}", read_log());
    let reason = "the totals are wrong";
    let decline = Action::Answer {
        notification,
        reply: Reply::No { reason: reason.into() },
    };
    let done = link.act(&decline);
    assert!(done.is_ok(), "{done:?}; the core: {}", read_log());

    let query = Query::ProjectStructure {
        project: "sample".into(),
    };
    let page = link.page(&query).map_err(|e| format!("{e:?}"))?;
    let Page::ProjectStructure(structure) = page else {
        return Err(format!("no structure page: {page:?}").into());
    };
    let parts: Vec<_> = structure.parts.iter().map(|p| (p.name.as_str(), p.view)).collect();
    let first_line = "Not like that:  the list \"jumps\"";
    assert_eq!(parts, [(first_line, true)]);

    let stop = Command::new(kapel).arg("stop").arg("--socket").arg(&socket).output()?;
    assert!(stop.status.success(), "{stop:?}");
    wait_for("the end of the core", || matches!(core.try_wait(), Ok(Some(_))))?;
    let journal = Core::open(&journal)?;
    let events = journal.events_after(0);
    let of_kind = |kind: &str| {
        let all = events.iter().map(|r| r.event());
        all.filter(|e| e.kind == kind).collect::<Vec<_>>()
    };
    let remarks = of_kind("owner_remark");
    assert_eq!(remarks.len(), 1, "{remarks:?}");
    assert_eq!(remarks[0].who.role, Role::Owner);
    let said = json!({"id": "1", "text": text, "version": number});
    assert_eq!(remarks[0].data, Some(said));
    let words = words_from_events(events);
    assert_eq!(words.len(), 1, "{words:?}");
    assert_eq!(words[0].kind, WordKind::Version);
    assert_eq!(words[0].subject.target, number);
    assert_eq!(words[0].verdict, Some(Verdict::No));
    assert_eq!(words[0].reason.as_deref(), Some(reason));
    let changes: Vec<_> = of_kind("plan_change")
        .iter()
        .filter_map(|e| e.data.as_ref())
        .map(|d| (d["change"].clone(), d["item"].clone(), d["parent"].clone()))
        .collect();
    let added = |item: String| (json!("added"), json!(item), json!([format!("version:{number}")]));
    assert_eq!(changes, [added("remark-1".into())]);
    let declined = of_kind("version_declined");
    assert_eq!(declined.len(), 1, "{declined:?}");
    assert_eq!(declined[0].who.role, Role::Program);
    let data = json!({"project": "sample", "version": number, "reason": reason});
    assert_eq!(declined[0].data, Some(data));
    let channels = channels_from_journal(events, "sample")?;
    assert_eq!(channels.fast, [version]);
    assert!(channels.stable.is_empty(), "{:?}", channels.stable);
    assert!(of_kind("version_released").is_empty());
    Ok(())
}
