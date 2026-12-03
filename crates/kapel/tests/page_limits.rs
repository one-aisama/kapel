//! A numeric setting changed over the client link of `kapel serve --project` reaches the running loop (R-106).
#![cfg(target_os = "linux")]

use kapel_core::client::CoreLink;
use kapel_link::{Action, LimitChange, LimitRow, Link, Page, Query};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The stand-in claude: on the user message of a session it marks the file `$OUT` and does no work.
const CLAUDE: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 1.0.0; exit 0; }
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    echo '{"type":"system","subtype":"init","session_id":"s","model":"m1","claude_code_version":"1.0.0","capabilities":[]}'
    : > "$OUT"
done
"#;

/// Builds the temp project and the stand-in programs of the device check; a child writes the scripts, so this
/// process never holds them open. The assumed usage equals the built-in stop threshold of 99 percent.
const SETUP: &str = r#"
mkdir -p "$1/repo/.kapel" "$1/bin" && printf '%s' "$4" > "$1/bin/claude" &&
printf '#!/bin/sh\necho 1.0\n' > "$1/bin/bwrap" && cp "$1/bin/bwrap" "$1/bin/socat" && chmod +x "$1"/bin/* &&
mkdir "$1/kapel" && echo 'usage_assumed_percent = 99' > "$1/kapel/config.toml" &&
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

fn usage_stop_row(link: &mut CoreLink) -> R<LimitRow> {
    let query = Query::ProjectLimits {
        project: "sample".into(),
    };
    match link.page(&query) {
        Ok(Page::ProjectLimits(rows)) => {
            let row = rows.into_iter().find(|row| row.name == "usage_stop_percent");
            Ok(row.ok_or("no row of the usage threshold")?)
        }
        other => Err(format!("no limits page: {other:?}").into()),
    }
}

fn now_ms() -> R<u64> {
    Ok(u64::try_from(
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
    )?)
}

#[test]
fn a_limit_set_over_the_socket_is_shown_with_its_history_and_used_by_the_loop() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-page-limits-{}", std::process::id()));
    let mut served = Served(None, dir.clone());
    let mut sh = Command::new("sh");
    sh.args(["-c", SETUP, "sh"]).arg(&dir).args([PROJECT, PLAN, CLAUDE]);
    assert!(sh.status()?.success());
    let (socket, out, log) = (dir.join("s.sock"), dir.join("out"), dir.join("core.log"));
    let mut path = dir.join("bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let mut serve = Command::new(env!("CARGO_BIN_EXE_kapel"));
    serve.arg("serve").arg("--journal").arg(dir.join("j.jsonl"));
    serve
        .arg("--socket")
        .arg(&socket)
        .arg("--project")
        .arg(dir.join("repo"));
    serve.env("PATH", path).env("HOME", &dir).env("OUT", &out);
    serve.env("XDG_CONFIG_HOME", &dir).env("XDG_DATA_HOME", &dir);
    serve.stdout(Stdio::null()).stderr(std::fs::File::create(&log)?);
    served.0 = Some(serve.spawn()?);

    let read_log = || std::fs::read_to_string(&log).unwrap_or_default();
    let refused = wait_for("the refused give-out", || read_log().contains("UsageThreshold"));
    refused.map_err(|e| format!("{e}; the core: {}", read_log()))?;
    assert!(!out.exists(), "a session started over the threshold");
    let mut link = CoreLink::new(socket, Duration::from_secs(5));
    let row = usage_stop_row(&mut link)?;
    assert_eq!((row.value, row.history), (99, Vec::new()));

    let before = now_ms()?;
    let raise = Action::SetLimit {
        project: "sample".into(),
        name: "usage_stop_percent".into(),
        value: 100,
        why: "room for one more".into(),
    };
    link.act(&raise).map_err(|e| format!("{e:?}"))?;
    let after = now_ms()?;
    let row = usage_stop_row(&mut link)?;
    let at_ms = row.history.first().ok_or("no history entry")?.at_ms;
    assert!((before..=after).contains(&at_ms), "{before} {at_ms} {after}");
    let want = LimitChange {
        was: 99,
        became: 100,
        who: "owner".into(),
        why: "room for one more".into(),
        at_ms,
    };
    assert_eq!((row.value, row.history), (100, vec![want]));
    let started = wait_for("the session of the unit", || out.exists());
    started.map_err(|e| format!("{e}; the core: {}", read_log()))?;
    Ok(())
}
