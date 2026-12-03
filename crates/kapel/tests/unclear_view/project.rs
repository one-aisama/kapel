//! The sample project of the live unclear view test and its stand-in agent (R-019, R-022).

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
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
  { id = "U-1", item = "P-1", title = "t", files = ["c.txt"], size = 10, check = "test -f c.txt", what = "paint the wall" },
  { id = "U-2", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "build the door" },
]
"#;

/// The role comes from the --model argument. The first executor meets an unclear view; the second one commits
/// once the file `$0.go` exists. The center asks, and keeps the task that carries the answer in `$0.second`.
const CLAUDE: &str = r#"#!/bin/sh
model="$*"
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$model" in
        *c1*)
            case "$line" in
                *inbox_item_answered*) printf '%s\n' "$line" > "$0.part" && mv "$0.part" "$0.second"; continue ;;
                *) answer='DECISION: ask\n{\"question\":\"which colour?\",\"options\":[\"red\",\"blue\"],\"recommended\":0}' ;;
            esac ;;
        *)
            case "$line" in
                *VERDICT*) answer='VERDICT: pass\nfine' ;;
                *'paint the wall'*) answer='UNCLEAR: which colour?' ;;
                *)
                    while [ -f "$0" ] && [ ! -f "$0.go" ]; do sleep 0.05; done
                    echo b > b.txt && git add -A &&
                        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
                    answer=done ;;
            esac ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// Writes the git repository with its first commit and the stand-in script into `dir`; returns both paths.
pub fn write(dir: &Path) -> Result<(PathBuf, PathBuf), Box<dyn std::error::Error>> {
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "start"],
    ] {
        let mut git = Command::new("git");
        git.arg("-C").arg(&repo);
        git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
        git.args(["-c", "commit.gpgsign=false"]);
        if !git.args(args).status()?.success() {
            return Err(format!("git {args:?} failed").into());
        }
    }
    let claude = dir.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let script = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", script, "sh", CLAUDE]).arg(&claude);
    if !sh.status()?.success() {
        return Err("the stand-in script was not written".into());
    }
    Ok((repo, claude))
}
