//! A served core walks a new project from its first template step to a building unit (R-109, R-142, R-124).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_journal::{Event, read::read_all};
use kapel_link::{Action, Link, NewProject, Page, Query, Reply};
use kapel_model::testdir::TestDir;
use kapel_project::template::Step;
use kapel_system::shipped::DEFAULT_SYSTEM;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A generous upper limit for a loaded machine: the wait ends as soon as its events arrive.
const LIMIT: Duration = Duration::from_secs(180);

/// The stand-in claude: writes the evidence of the template step a message names and ends its turn; a reviewer
/// passes; any other session, the unit's among them, only shows its init.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
t=.kapel/template
put() { mkdir -p "${1%/*}" && f=$1 && shift && printf '%s\n' "$@" > "$f"; }
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.0.0","capabilities":[]}'
    answer=done
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *'step is \"Description\"'*) put $t/description.toml 'task = "t"' 'goal = "g"' 'in_scope = ["a"]' \
            'out_of_scope = ["b"]' 'constraints = ["c"]' 'unclear = []' 'scenarios = [{ text = "s", check = "c" }]' ;;
        *'step is \"Principles\"'*) put $t/principles.toml 'principles = ["tests first"]' ;;
        *'step is \"Requirements\"'*) put docs/requirements.md "$(for n in 'functional suitability' 'performance efficiency' compatibility 'interaction capability' reliability security maintainability flexibility safety; do echo "Not relevant: $n: a stand-in"; done)" '### R-001 One' '- What: a thing' '- Check: test: it' \
            '- Source: the description' '- Origin: derived' ;;
        *'step is \"View confirmation\"'*) put $t/retelling.toml 'number = 1' 'text = "a thing"' ;;
        *'step is \"Stack\"'*) put $t/stack.toml 'context = "c"' 'recommended = 0' 'consequences = "x"' \
            'options = [{ name = "Rust", comparison = "fast" }, { name = "Go", comparison = "simple" }]' \
            'decision = { owner = { option = 0 } }' ;;
        *'step is \"Structure\"'*) put $t/structure.toml '[system_in_environment]' 'text = "user"' 'baseline = 1' \
            '[major_parts]' 'text = "core"' 'baseline = 1' ;;
        *'step is \"Skeleton\"'*) put $t/skeleton.toml 'build = "true"' 'linter = "true"' 'tests = "true"' 'timeout = 60'
            echo '{}' > package.json && put node_modules/.bin/eslint '#!/bin/sh' && chmod +x node_modules/.bin/eslint ;;
        *'step is \"Plan\"'*) put plan/plan.toml 'wave = 1' 'item = [{ id = "P-001", title = "t", parent = ["R-001"], wave = 1 }]' \
            'unit = [{ id = "U-001", item = "P-001", title = "t", what = "w", files = ["a.txt"], size = 10, check = "true" }]' ;;
        *'waits for the owner in Notifications'*) ;;
        *) continue ;;
    esac
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// Builds the stand-in and the local config in a child, so this process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/bin" "$1/kapel" && printf '%s' "$2" > "$1/bin/claude" && chmod +x "$1/bin/claude" &&
echo 'usage_assumed_percent = 10' > "$1/kapel/config.toml"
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

#[test]
fn a_served_core_walks_a_new_project_from_its_first_step_to_a_building_unit() -> R {
    let folder = TestDir::new("creation-walk")?;
    let dir = folder.to_path_buf();
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).arg(CLAUDE);
    assert!(sh.status()?.success());
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let path = format!("{}:{}", dir.join("bin").display(), std::env::var("PATH")?);
    let mut serve = Command::new(env!("CARGO_BIN_EXE_kapel"));
    serve.args(["serve", "--journal", "j.jsonl", "--socket", "s.sock"]);
    serve.current_dir(&dir).env("PATH", path).env("HOME", &dir);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.stdout(Stdio::null());
    serve.stderr(std::fs::File::create(dir.join("core.log"))?);
    served.0 = Some(serve.spawn()?);

    let mut link = CoreLink::new(socket, LIMIT);
    let started = Instant::now();
    // The socket appears only once the core has bound it.
    while link.page(&Query::Notifications).is_err() {
        assert!(started.elapsed() < LIMIT, "no socket");
        std::thread::sleep(Duration::from_millis(20));
    }
    link.act(&Action::AddConnection {
        name: "conn-a".into(),
        harness: "claude_code".into(),
        login: "work".into(),
        device: "local".into(),
    })
    .map_err(|e| format!("{e:?}"))?;
    let project = NewProject {
        name: "fresh".into(),
        connection: "conn-a".into(),
        device: "local".into(),
        folder: dir.join("fresh").display().to_string(),
        extra_connections: Vec::new(),
        extra_devices: Vec::new(),
        system: DEFAULT_SYSTEM.into(),
        idea: String::new(),
    };
    link.act(&Action::CreateProject { project })
        .map_err(|e| format!("{e:?}"))?;

    let mut answered = Vec::new();
    let events: Vec<Event> = loop {
        let events: Vec<Event> = read_all(&journal)?.events.iter().map(|r| r.event().clone()).collect();
        let done = events.iter().filter(|e| e.kind == "project_step_done").count();
        let building = |e: &Event| e.kind == "session_created" && e.unit.as_deref() == Some("U-001");
        if done == Step::all().len() && events.iter().any(building) {
            break events;
        }
        if let Ok(Page::Notifications(listed)) = link.page(&Query::Notifications) {
            // The view and stack items of the steps get the owner's yes.
            for item in listed.into_iter().filter(|n| n.id.contains("step/fresh/")) {
                if !answered.contains(&item.id) {
                    let text = item.options.first().ok_or("no option")?.clone();
                    let reply = Reply::Choice { index: 0, text };
                    let notification = item.id.clone();
                    link.act(&Action::Answer { notification, reply })
                        .map_err(|e| format!("{e:?}"))?;
                    answered.push(item.id);
                }
            }
        }
        let log = || std::fs::read_to_string(dir.join("core.log")).unwrap_or_default();
        assert!(started.elapsed() < LIMIT, "{}\n{events:#?}", log());
        std::thread::sleep(Duration::from_millis(50));
    };

    assert_eq!(answered.len(), 2, "{answered:?}");
    let steps: Vec<&Event> = events.iter().filter(|e| e.kind == "project_step_done").collect();
    let named: Vec<_> = steps
        .iter()
        .filter_map(|e| Some(e.data.as_ref()?["step"].clone()))
        .collect();
    assert_eq!(serde_json::Value::from(named), serde_json::to_value(Step::all())?);
    // `kapel step` works only on a stopped core: this one served the whole walk, so its keeper recorded every step.
    assert!(served.0.as_mut().ok_or("no core")?.try_wait()?.is_none());
    let last = steps.last().ok_or("no step")?.seq;
    let creation = |e: &&Event| e.who.session.as_ref().is_some_and(|s| s.starts_with("creation-"));
    let mut early = events.iter().filter(|e| e.seq < last).filter(creation);
    assert!(!early.any(|e| e.kind == "session_dropped"), "{events:#?}");
    Ok(())
}
