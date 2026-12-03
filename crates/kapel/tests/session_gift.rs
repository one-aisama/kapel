//! End to end: what a served executor session may do with Kapel's tools and permissions (R-005, R-006, R-015).
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "shared with the unclear view test, which uses more of it")]
#[path = "unclear_view/served.rs"]
mod served;

use kapel_claude::outgoing::allow_tool;
use kapel_journal::{Event, read_all};
use kapel_link::{Action, Link, NotificationKind, Page, Query, Reply};
use serde_json::{Value, json};
use served::{serve, wait_for};
use std::path::Path;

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

    /// The executor sends three requests, one after the answer to the other, and writes every answer it
    /// gets to the file `$0.got`. It never ends its turn.
    const CLAUDE: &str = r#"#!/bin/sh
ask() { printf '{"type":"control_request","request_id":"%s","request":%s}\n' "$1" "$2"; }
reply() {
    while read -r answer; do
        case "$answer" in *'"type":"control_response"'*) printf '%s\n' "$answer" >> "$0.got"; return ;; esac
    done
}
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$PWD" in */U-1) ;; *) continue ;; esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    ask q1 '{"subtype":"mcp_message","server_name":"kapel","message":{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"task","arguments":{"unit":"U-9"}}}}'
    reply
    ask q2 '{"subtype":"can_use_tool","tool_name":"TaskStop","input":{}}'
    reply
    ask q3 '{"subtype":"can_use_tool","tool_name":"WebFetch","input":{"url":"https://example.invalid/"}}'
    reply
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

/// The first event of this kind in the served journal, once it is there.
fn journalled(journal: &Path, kind: &str) -> R<Event> {
    let mut found = None;
    wait_for(kind, || {
        let read = read_all(journal).map_err(|e| e.to_string())?;
        let mut events = read.events.iter().map(|r| r.event());
        found = events.find(|e| e.kind == kind).cloned();
        found.as_ref().map(drop).ok_or_else(|| "no such event".into())
    })?;
    Ok(found.ok_or("no such event")?)
}

/// The answers the session has got, once there are `count` of them.
fn answers(got: &Path, count: usize) -> R<Vec<Value>> {
    let mut text = String::new();
    wait_for("the answers in the session", || {
        text = std::fs::read_to_string(got).unwrap_or_default();
        let whole = text.matches('\n').count() >= count;
        whole.then_some(()).ok_or_else(|| text.clone())
    })?;
    Ok(text.lines().map(serde_json::from_str).collect::<Result<_, _>>()?)
}

#[test]
fn a_served_executor_gets_only_what_the_rules_give() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-session-gift-{}", std::process::id()));
    let (served, mut link) = serve(dir)?;
    let (journal, got) = (served.dir.join("j.jsonl"), served.dir.join("claude.got"));

    let refused = journalled(&journal, "task_refused")?;
    assert_eq!(refused.data.as_ref().ok_or("no data")?["unit"], "U-9");
    let session = refused.who.session.ok_or("no session")?;
    let unruled = journalled(&journal, "permission_no_rule")?;
    assert_eq!(unruled.who.session.as_ref(), Some(&session));
    assert_eq!(unruled.data.ok_or("no data")?["tool"], "TaskStop");

    let mut waiting = None;
    wait_for("the permission item", || {
        let page = link.page(&Query::Notifications);
        let Ok(Page::Notifications(listed)) = &page else {
            return Err(format!("{page:?}"));
        };
        let mut asking = listed.iter().filter(|n| n.kind == NotificationKind::Permission);
        let item = asking.find(|n| n.session.as_ref() == Some(&session));
        waiting = item.map(|n| n.id.clone());
        waiting.as_ref().map(drop).ok_or_else(|| format!("{listed:?}"))
    })?;
    // The item is up and the owner has said nothing: the WebFetch request must have no answer. The pause
    // gives an answer sent together with the item the time to reach the session's file.
    answers(&got, 2)?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let early = answers(&got, 2)?;
    assert_eq!(early.len(), 2, "{early:?}");
    let allowed = link.act(&Action::Answer {
        notification: waiting.ok_or("no item")?,
        reply: Reply::Allow,
    });
    assert!(allowed.is_ok(), "{allowed:?}");

    let answers = answers(&got, 3)?;
    let task = &answers[0]["response"]["response"]["mcp_response"]["result"];
    assert_eq!(task["isError"], true, "{task}");
    let unruled = &answers[1]["response"]["response"];
    assert_eq!(unruled["behavior"], "deny", "{unruled}");
    let allow = allow_tool("q3", &json!({"url": "https://example.invalid/"}));
    assert_eq!(answers[2], serde_json::from_str::<Value>(&allow)?);
    Ok(())
}
