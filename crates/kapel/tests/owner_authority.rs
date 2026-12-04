//! A session of a served core cannot act as the owner: its `kapel stop` is refused, the owner's is not (R-021).
#![cfg(target_os = "linux")]

use kapel_core::core::Core;
use kapel_core::server::request;
use serde_json::json;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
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

/// The stand-in claude: on the user message its session asks the core to stop and writes what came of it, with the
/// mark the session carries, to the file `$OUT`.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$PWD" in */U-1) ;; *) continue ;; esac
    echo '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.0.0","capabilities":[]}'
    "$KAPEL" stop --socket "$SOCKET" > "$OUT.part" 2>&1
    echo "exit $? mark $KAPEL_CORE" >> "$OUT.part"
    mv "$OUT.part" "$OUT"
done
"#;

/// Builds the temp project and the stand-in programs of the device check; a child writes the scripts, so this
/// process never holds them open.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" "$1/bin" && printf '%s' "$4" > "$1/bin/claude" &&
printf '#!/bin/sh\necho 1.0\n' > "$1/bin/bwrap" && cp "$1/bin/bwrap" "$1/bin/socat" && chmod +x "$1"/bin/* &&
mkdir "$1/kapel" && echo 'usage_assumed_percent = 10' > "$1/kapel/config.toml" &&
cd "$1/repo" && printf '%s' "$2" > .kapel/project.toml && printf '%s' "$3" > plan.toml &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start
"#;

const WAIT: Duration = Duration::from_secs(60);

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
        if started.elapsed() > WAIT {
            return Err(format!("timed out waiting for {what}").into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[test]
fn a_session_cannot_stop_the_core_and_the_owner_can() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-owner-authority-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let (journal, socket, out) = (dir.join("j.jsonl"), dir.join("s.sock"), dir.join("out"));
    let mut path = dir.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let kapel = env!("CARGO_BIN_EXE_kapel");
    let mut serve = Command::new(kapel);
    serve.arg("serve").arg("--journal").arg(&journal);
    serve
        .arg("--socket")
        .arg(&socket)
        .arg("--project")
        .arg(dir.join("repo"));
    serve.env("PATH", path).env("HOME", &dir);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.env("KAPEL", kapel).env("SOCKET", &socket).env("OUT", &out);
    let log = std::fs::File::create(dir.join("core.log"))?;
    let core = serve.stdout(Stdio::null()).stderr(log).spawn()?;
    let own = core.id();
    let core = served.0.insert(core);

    let waited = wait_for("the stop of the session", || out.exists());
    let log = std::fs::read_to_string(dir.join("core.log"))?;
    waited.map_err(|e| format!("{e}; the core: {log}"))?;
    let refused = "kapel stop: owner actions come only from the owner's interface";
    assert_eq!(
        std::fs::read_to_string(&out)?,
        format!("{refused}\nexit 1 mark {own}\n")
    );
    assert!(core.try_wait()?.is_none(), "the core is gone");
    let state = request(&socket, r#"{"type":"state"}"#, WAIT)?;
    assert!(state.iter().any(|line| line.contains("\"state\"")), "{state:?}");

    let stop = Command::new(kapel).arg("stop").arg("--socket").arg(&socket).output()?;
    assert!(stop.status.success(), "{stop:?}");
    let mut ended = None;
    wait_for("the end of the core", || {
        ended = core.try_wait().ok().flatten();
        ended.is_some()
    })?;
    assert!(ended.is_some_and(|status| status.success()));
    let journal = Core::open(&journal)?;
    let events = journal.events_after(0).iter().map(|r| r.event());
    let owner: Vec<_> = events
        .filter(|e| ["owner_action_refused", "owner_command"].contains(&e.kind.as_str()))
        .map(|e| (e.kind.as_str(), e.data.clone()))
        .collect();
    // The only command is the one of this process, which came after the refusal.
    assert_eq!(owner.len(), 2, "{owner:?}");
    assert_eq!(owner[0], ("owner_action_refused", Some(json!({"request": "stop"}))));
    assert_eq!(owner[1].0, "owner_command", "{owner:?}");
    Ok(())
}
