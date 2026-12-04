//! A view sent over the client link of `kapel serve --project` comes back as the center's retelling to confirm (R-046).
#![cfg(unix)]

use kapel_core::client::CoreLink;
use kapel_journal::State;
use kapel_journal::read::read_all;
use kapel_link::{Action, Link, Page, Query};
use kapel_model::UnitStatus;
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

/// The stand-in claude. An executor writes its process id to `$OUT.<unit>` and keeps its turn open. The center
/// retells the view.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
model="$*"
init='{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.0.0","capabilities":[]}'
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$model" in
        *c1*)
            case "$line" in
                *'changed a view'*)
                    answer='DECISION: view\n{\"retelling\":\"the wall is blue\",\"requirements\":[1]}' ;;
            esac
            echo "$init"
            printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}' ;;
        *)
            echo "$init"
            echo $$ > "$OUT.$$" && mv "$OUT.$$" "$OUT.${PWD##*/}"
            exec sleep 300 ;;
    esac
done
"#;

/// Builds the temp project and the stand-in programs; a child writes the scripts, so this
/// process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" "$1/bin" && printf '%s' "$4" > "$1/bin/claude" &&
printf '#!/bin/sh\necho 1.0\n' > "$1/bin/bwrap" && cp "$1/bin/bwrap" "$1/bin/socat" && chmod +x "$1"/bin/* &&
mkdir "$1/kapel" && echo 'usage_assumed_percent = 10' > "$1/kapel/config.toml" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a wall\n\n### R-002 Two\n- What: a door\n' > reqs.md && git init -q -b main &&
git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

/// The served core, once started, and its temp folder; both go away also after a failed assert.
struct Served(Option<Child>, PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        if let Some(core) = &mut self.0 {
            // A stop ends the sessions too; the kill is for a core that does not answer.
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
fn a_sent_view_comes_back_as_a_retelling_to_confirm() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-view-change-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let (journal, socket, out) = (dir.join("j.jsonl"), dir.join("s.sock"), dir.join("out"));
    let log = dir.join("core.log");
    let mut path = dir.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let mut serve = Command::new(env!("CARGO_BIN_EXE_kapel"));
    serve.arg("serve").arg("--journal").arg(&journal);
    serve
        .arg("--socket")
        .arg(&socket)
        .arg("--project")
        .arg(dir.join("repo"));
    serve.env("PATH", path).env("HOME", &dir).env("OUT", &out);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.stdout(Stdio::null()).stderr(std::fs::File::create(&log)?);
    served.0 = Some(serve.spawn()?);
    let seen = || {
        let log = std::fs::read_to_string(&log).unwrap_or_default();
        let events = read_all(&journal).map(|read| read.events);
        format!("the core: {log}\njournal: {events:#?}")
    };
    let (first, second) = (dir.join("out.U-1"), dir.join("out.U-2"));
    wait_for("both executor sessions", &seen, || first.exists() && second.exists())?;
    let mut link = CoreLink::new(socket.clone(), Duration::from_secs(5));
    let change = Action::ChangeView {
        project: "sample".into(),
        text: "paint the wall blue".into(),
    };
    link.act(&change).map_err(|e| format!("{e:?}; {}", seen()))?;
    let mut asked = None;
    wait_for("the retelling to confirm", &seen, || {
        if let Ok(Page::Notifications(listed)) = link.page(&Query::Notifications) {
            asked = listed.into_iter().find(|n| n.id == "inbox/view-1-confirm");
        }
        asked.is_some()
    })?;
    let asked = asked.ok_or("no notification")?;
    assert!(asked.title.contains("the wall is blue"), "{asked:?}");
    let state = State::from_events(&read_all(&journal)?.events);
    for (unit, file) in [("U-1", &first), ("U-2", &second)] {
        let status = state.status_in("sample", unit);
        assert_eq!(status, Some(UnitStatus::Running), "{unit}; {}", seen());
        let mut probe = Command::new("sh");
        probe.args(["-c", r#"kill -0 "$1""#, "sh"]);
        probe.arg(std::fs::read_to_string(file)?.trim());
        assert!(probe.status()?.success(), "{unit}; {}", seen());
    }
    Ok(())
}
