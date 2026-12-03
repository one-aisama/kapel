//! The served loop records the statuses of a plan item up to done in a local run with a stand-in claude (R-040).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_model::{ItemStatus, UnitStatus};
use std::path::{Path, PathBuf};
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
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
roles.center = { model = "c1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

/// The executor commits only once the file `go` lies next to the script, so the unit stays running until then.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
            while [ ! -e "$(dirname "$0")/go" ]; do sleep 0.05; done
            echo b > b.txt && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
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

/// Runs git in `repo`, which must succeed.
fn git(repo: &Path, args: &[&str]) -> R {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
    git.args(["-c", "commit.gpgsign=false"]);
    let output = git.args(args).output()?;
    assert!(output.status.success(), "git {args:?}: {output:?}");
    Ok(())
}

#[test]
fn the_item_goes_detailed_in_progress_and_done_only_after_its_unit() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-item-status-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    git(&repo, &["init", "-q", "-b", "main"])?;
    git(&repo, &["add", "-A"])?;
    git(&repo, &["commit", "-q", "-m", "start"])?;
    let claude = dir.0.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", CLAUDE]).arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let item = |core: &Core| kapel_wire::itemstatus::last(core.events_after(0), "sample", "P-1");
    let deadline = Instant::now() + Duration::from_secs(60);
    for wanted in [ItemStatus::Detailed, ItemStatus::InProgress, ItemStatus::Done] {
        while item(&core) != Some(wanted) && Instant::now() < deadline {
            driver.turn(&mut core);
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(item(&core), Some(wanted), "{:#?}", core.events_after(0));
        if wanted == ItemStatus::InProgress {
            std::fs::write(dir.0.join("go"), "")?;
        }
    }

    let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
    let statuses = events.iter().filter(|e| e.kind == "item_status");
    let statuses: Vec<_> = statuses.filter_map(|e| e.data.as_ref()?["status"].as_str()).collect();
    assert_eq!(statuses.len(), 3, "{statuses:?}");
    let at = |kind: &str, status: serde_json::Value| {
        let found = |data: &serde_json::Value| data["status"] == status;
        events
            .iter()
            .position(|e| e.kind == kind && e.data.as_ref().is_some_and(found))
    };
    let unit_done = at("status", serde_json::to_value(UnitStatus::Done)?);
    let item_done = at("item_status", serde_json::to_value(ItemStatus::Done)?);
    assert!(
        unit_done.is_some() && unit_done < item_done,
        "{unit_done:?} {item_done:?}"
    );
    Ok(())
}
