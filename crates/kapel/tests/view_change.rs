//! A view sent over the client link of `kapel serve --project` is retold; its confirmation redirects the affected unit (R-046).
#![cfg(unix)]

use kapel_core::client::CoreLink;
use kapel_journal::{State, read::read_all};
use kapel_link::{Action, JobKind, JobState, Link, Page, Query, Reply};
use kapel_model::UnitStatus;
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
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [
  { id = "P-1", title = "t", parent = ["R-001"], wave = 1 },
  { id = "P-2", title = "t", parent = ["R-002"], wave = 1 },
]
unit = [
  { id = "U-1", item = "P-1", title = "t", files = ["a.txt"], size = 10, check = "test -f a.txt", what = "w" },
  { id = "U-2", item = "P-2", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" },
]
"#;

/// The stand-in claude: an executor writes its process id to `$OUT.<unit>`; the center retells the view and keeps
/// the task of the redirected case in `$OUT.redirected`.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
init='{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.0.0","capabilities":[]}'
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$*" in
        *c1*)
            case "$line" in *'Case: redirected'*)
                echo "$init"
                printf '%s\n' "$line" > "$OUT.$$" && mv "$OUT.$$" "$OUT.redirected"
                exec sleep 300 ;;
            esac
            case "$line" in *'changed a view'*) answer='DECISION: view\n{\"retelling\":\"the wall is blue\",\"requirements\":[1]}' ;; esac
            echo "$init"
            printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}' ;;
        *)
            echo "$init"
            echo $$ > "$OUT.$$" && mv "$OUT.$$" "$OUT.${PWD##*/}"
            exec sleep 300 ;;
    esac
done
"#;

/// Builds the temp project and the stand-ins in a child, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" "$1/bin" && printf '%s' "$4" > "$1/bin/claude" &&
printf '#!/bin/sh\necho 1.0\n' > "$1/bin/bwrap" && cp "$1/bin/bwrap" "$1/bin/socat" && chmod +x "$1"/bin/* &&
mkdir "$1/kapel" && echo 'usage_assumed_percent = 10' > "$1/kapel/config.toml" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a wall\n\n### R-002 Two\n- What: a door\n' > reqs.md && git init -q -b main &&
git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// The served core and its temp folder, removed also after a failed assert: stop ends the sessions, kill the core.
struct Served(Option<Child>, PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(core) = &mut self.0 {
            let mut stop = Command::new(env!("CARGO_BIN_EXE_kapel"));
            drop(stop.arg("stop").arg("--socket").arg(self.1.join("s.sock")).output());
            drop(core.kill());
            drop(core.wait());
        }
        drop(std::fs::remove_dir_all(&self.1));
    }
}

fn wait_for(what: &str, seen: &dyn Fn() -> String, mut done: impl FnMut() -> bool) -> R {
    let started = Instant::now();
    while !done() {
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("timed out waiting for {what}; {}", seen()).into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[test]
fn a_confirmed_view_redirects_only_the_affected_running_unit() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-view-change-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let path = format!("{}:{}", dir.join("bin").display(), std::env::var("PATH")?);
    let mut serve = Command::new(env!("CARGO_BIN_EXE_kapel"));
    serve.args(["serve", "--journal", "j.jsonl"]);
    serve.args(["--socket", "s.sock", "--project", "repo"]);
    serve.current_dir(&dir).env("PATH", path).env("HOME", &dir);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.env("OUT", dir.join("out")).stdout(Stdio::null());
    serve.stderr(std::fs::File::create(dir.join("core.log"))?);
    served.0 = Some(serve.spawn()?);
    let seen = || {
        let log = std::fs::read_to_string(dir.join("core.log")).unwrap_or_default();
        let events = read_all(&journal).map(|read| read.events);
        format!("the core: {log}\njournal: {events:#?}")
    };
    let (first, second) = (dir.join("out.U-1"), dir.join("out.U-2"));
    wait_for("both executor sessions", &seen, || first.exists() && second.exists())?;
    let mut link = CoreLink::new(socket.clone(), Duration::from_secs(5));
    let (project, text) = ("sample".into(), "paint the wall blue".into());
    let change = Action::ChangeView { project, text };
    link.act(&change).map_err(|e| format!("{e:?}; {}", seen()))?;
    let mut asked = None;
    wait_for("the retelling to confirm", &seen, || {
        if let Ok(Page::Notifications(listed)) = link.page(&Query::Notifications) {
            asked = listed.into_iter().find(|n| n.id == "inbox/view-1-confirm");
        }
        asked.is_some()
    })?;
    let asked = asked.ok_or("no notification")?;
    assert!(asked.title.contains("the wall is blue"), "{}", asked.title);
    let state = State::from_events(&read_all(&journal)?.events);
    for (unit, file) in [("U-1", &first), ("U-2", &second)] {
        let status = state.status_in("sample", unit);
        assert_eq!(status, Some(UnitStatus::Running), "{unit}; {}", seen());
        let (mut probe, pid) = (Command::new("sh"), std::fs::read_to_string(file)?);
        probe.args(["-c", r#"kill -0 "$1""#, "sh", pid.trim()]);
        assert!(probe.status()?.success(), "{unit}; {}", seen());
    }
    let text = asked.options.first().ok_or("no option")?.clone();
    let reply = Reply::Choice { index: 0, text };
    let notification = asked.id;
    let yes = Action::Answer { notification, reply };
    link.act(&yes).map_err(|e| format!("{e:?}; {}", seen()))?;
    let kept = dir.join("out.redirected");
    wait_for("the center's redirected case", &seen, || kept.exists())?;
    let task = std::fs::read_to_string(&kept)?;
    assert!(task.contains("Unit U-1: "), "{task}");
    let told = r#"view_redirected {\"id\":\"view-1\",\"retelling\":\"the wall is blue\"}"#;
    assert!(task.contains(told), "{task}");
    let events = read_all(&journal)?.events;
    let all = |kind: &'static str| events.iter().map(|r| r.event()).filter(move |e| e.kind == kind);
    let impacts: Vec<_> = all("view_impact").map(|e| e.data.clone()).collect();
    let want = json!({"id": "view-1", "requirements": [1], "items": ["P-1"], "in_flight": ["U-1"],
        "finished_code": [], "not_started": [], "going_on": ["U-2"]});
    assert_eq!(impacts, [Some(want)], "{}", seen());
    let redirected: Vec<_> = all("view_redirected").map(|e| e.unit.as_deref()).collect();
    assert_eq!(redirected, [Some("U-1")], "{}", seen());
    let state = State::from_events(&events);
    let status = |unit| state.status_in("sample", unit);
    assert_eq!(status("U-1"), Some(UnitStatus::WaitsAnswer), "{}", seen());
    assert_eq!(status("U-2"), Some(UnitStatus::Running), "{}", seen());
    let (mut probe, pid) = (Command::new("sh"), std::fs::read_to_string(&second)?);
    probe.args(["-c", r#"kill -0 "$1""#, "sh", pid.trim()]);
    assert!(probe.status()?.success(), "{}", seen());
    let project = "sample".into();
    let page = link.page(&Query::ProjectJobs { project });
    let Ok(Page::ProjectJobs(jobs)) = page else {
        return Err(format!("not the jobs page: {page:?}; {}", seen()).into());
    };
    let mut active = jobs.active.iter().filter(|job| job.unit.as_deref() == Some("U-2"));
    let running = active.any(|job| job.kind == JobKind::Run && job.state == JobState::Running);
    assert!(running, "{:?}; {}", jobs.active, seen());
    Ok(())
}
