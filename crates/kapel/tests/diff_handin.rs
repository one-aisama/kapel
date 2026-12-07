//! A hand-in over the unit size limit goes back to the executor before any review (R-050).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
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
settings = { unit_size_limit = 1 }
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.rs"], size = 1, check = "test -f b.rs", what = "w" }]
"#;

/// The executor commits a file over the limit. It amends it only in the same process, on the message
/// that names the size step.
const CLAUDE: &str = r#"#!/bin/sh
commit() { git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -q "$@"; }
worked=
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *'Failed step: unit size'*)
            [ "$worked" ] && echo 'fn a() {}' > b.rs && commit --amend -m small || exit 1
            answer=fixed ;;
        *)
            printf 'fn a() {}\nfn b() {}\nfn c() {}\n' > b.rs && commit -m big || exit 1
            worked=1 answer=done ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn a_commit_over_the_size_limit_is_fixed_before_the_review() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-diff-handin-{}", std::process::id())));
    let repo = dir.0.join("repo");
    let claude = dir.0.join("claude");
    // A child writes the files: no handle of this process can keep the script busy when it is run.
    let setup = r#"mkdir -p "$1/.kapel" && printf '%s' "$3" > "$1/.kapel/project.toml" &&
printf '%s' "$4" > "$1/plan.toml" && printf '%s' "$5" > "$2" && chmod +x "$2" && cd "$1" &&
printf '### R-001 One\n- What: a thing\n' > reqs.md && git init -q -b main && git add -A &&
git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start"#;
    let mut sh = Command::new("sh");
    sh.args(["-c", setup, "sh"]).arg(&repo).arg(&claude);
    assert!(sh.args([PROJECT, PLAN, CLAUDE]).status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let reviewed = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "review_verdict");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !reviewed(&core) && Instant::now() < deadline {
        driver.turn(&mut core);
        std::thread::sleep(Duration::from_millis(50));
    }
    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    assert!(reviewed(&core), "journal: {events:#?}");

    let attempt: Vec<String> = events
        .iter()
        .filter_map(|e| match (e.kind.as_str(), &e.data) {
            ("session_created", Some(data)) if data["role"] != "center" => data["role"].as_str().map(str::to_owned),
            ("result_handed_in", Some(data)) => data["commit"].as_str().map(str::to_owned),
            _ => None,
        })
        .collect();
    // The branch holds the amended commit: it is the only one handed in, and the review follows it.
    let mut git = Command::new("git");
    let tip = git.current_dir(&repo).args(["log", "-1", "--format=%H %s", "unit/U-1"]);
    let tip = String::from_utf8(tip.output()?.stdout)?;
    let (commit, subject) = tip.trim().split_once(' ').ok_or("no unit commit")?;
    assert_eq!(subject, "small");
    assert_eq!(attempt, ["executor", commit, "reviewer"], "journal: {events:#?}");
    Ok(())
}
