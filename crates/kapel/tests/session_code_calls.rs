//! End to end: the served journal shows the calls a session makes to the code reading tools (R-093).
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "shared with the unclear view test, which uses more of it")]
#[path = "unclear_view/served.rs"]
mod served;

use kapel_journal::read_all;
use served::{serve, wait_for};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The project `served` writes: one unit, so the served loop starts one executor.
mod project {
    use std::path::{Path, PathBuf};
    use std::process::Command;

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

    /// The executor's turn calls the code map tool. It never ends its turn.
    const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$PWD" in */U-1) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t","name":"mcp__kapel__code_map","input":{}}]}}'
done
"#;

    pub fn write(dir: &Path) -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
        let repo = dir.join("repo");
        let claude = dir.join("claude");
        // A child writes the files: no handle of this process can keep the script busy when it is run.
        let setup = r#"mkdir -p "$1/.kapel" && printf '%s' "$3" > "$1/.kapel/project.toml" &&
printf '%s' "$4" > "$1/plan.toml" && printf '%s' "$5" > "$2" && chmod +x "$2" && cd "$1" &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start"#;
        let mut sh = Command::new("sh");
        sh.args(["-c", setup, "sh"]).arg(&repo).arg(&claude);
        if !sh.args([PROJECT, PLAN, CLAUDE]).status()?.success() {
            return Err("the sample project was not written".into());
        }
        Ok((repo, claude))
    }
}

#[test]
fn the_served_journal_shows_a_call_of_a_code_tool() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-session-code-calls-{}", std::process::id()));
    let (served, _link) = serve(dir)?;
    let journal = served.dir.join("j.jsonl");

    let mut found = None;
    wait_for("the tool call", || {
        let read = read_all(&journal).map_err(|e| e.to_string())?;
        let mut events = read.events.iter().map(|r| r.event());
        found = events.find(|e| e.kind == "tool_call").cloned();
        found.as_ref().map(drop).ok_or_else(|| "no tool_call event".into())
    })?;
    let call = found.ok_or("no tool_call event")?;
    assert_eq!(call.data.ok_or("no data")?["name"], "mcp__kapel__code_map");
    assert!(call.who.session.is_some(), "{:?}", call.who);
    Ok(())
}
