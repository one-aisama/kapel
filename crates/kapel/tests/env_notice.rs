//! A newer or broken environment package starts no unit and is listed once in the notifications (R-083, R-124).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_link::{Page, Query};
use kapel_pages::{backend::Backend, live::NoLive};
use std::path::{Path, PathBuf};
use std::process::Command;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "2"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "true", what = "w" }]
"#;

/// A stand-in claude that answers every prompt and does no work.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"ok"}'
done
"#;

/// Case name, a text of the installed file, what replaces its first occurrence, the title of the notification.
const CASES: [(&str, &str, &str, &str); 2] = [
    (
        "newer",
        r#""version": 2"#,
        r#""version": 3"#,
        "Environment package on device local: newer than the project (installed 3, expected 2)",
    ),
    ("broken", "{", "", "Environment package on device local: broken"),
];

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

/// Writes the sample project and the stand-in claude into `dir`.
fn sample(dir: &Path) -> R {
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    std::fs::write(repo.join(".kapel/project.toml"), PROJECT)?;
    std::fs::write(repo.join("plan.toml"), PLAN)?;
    std::fs::write(repo.join("reqs.md"), "### R-001 One\n- What: a thing\n")?;
    // A child writes the script, so that no writer of it is open in this process when it is run.
    let script = r#"printf '%s' "$1" > claude && chmod +x claude && cd repo && git init -q -b main && git add -A &&
        git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -q -m start"#;
    let mut command = Command::new("sh");
    command.current_dir(dir).args(["-c", script, "sh", CLAUDE]);
    assert!(command.status()?.success());
    Ok(())
}

#[test]
fn a_newer_or_broken_package_starts_nothing_and_is_listed_once() -> R {
    for (case, from, to, title) in CASES {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-env-notice-{case}-{}", std::process::id())));
        sample(&dir.0)?;
        let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
        let options = ServeOptions {
            project: dir.0.join("repo"),
            config_text: "usage_assumed_percent = 10".into(),
            claude: dir.0.join("claude").to_string_lossy().into_owned(),
        };
        let mut driver = build_driver(&mut core, options)?;
        let installed = dir.0.join("units/.environment.json");
        let text = std::fs::read_to_string(&installed)?;
        std::fs::write(&installed, text.replacen(from, to, 1))?;
        for _ in 0..4 {
            let turn = format!("{:?}", driver.turn(&mut core));
            assert!(!turn.contains("Started { unit"), "{case}: {turn}");
        }
        let page = Backend::new(NoLive).page_at(&core, &Query::Notifications, 0);
        let Ok(Page::Notifications(items)) = page else {
            return Err(format!("{case}: {page:?}").into());
        };
        let titles: Vec<_> = items.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, [title], "{case}");
    }
    Ok(())
}
