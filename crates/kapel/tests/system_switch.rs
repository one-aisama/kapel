//! End to end: the owner switches the project's system while a served unit is at work (R-135, R-005).
#![cfg(target_os = "linux")]

#[allow(dead_code, reason = "shared with the unclear view test, which uses more of it")]
#[path = "unclear_view/served.rs"]
mod served;

use kapel::wire_register::register_event;
use kapel_core::core::Core;
use kapel_journal::{Event, Who, read_all};
use kapel_link::{Action, Link};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::projectsystem::switch_system;
use kapel_system::replay::replay;
use serde_json::json;
use served::{serve, wait_for};
use std::path::Path;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// The project `served` writes: two units, the second after the first.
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
gate = [{ name = "a", run = "test -f reqs.md", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
  { id = "U-1", item = "P-1", title = "t", files = ["U-1.txt"], size = 10, check = "test -f U-1.txt", what = "w" },
  { id = "U-2", item = "P-1", title = "t", files = ["U-2.txt"], size = 10, check = "test -f U-2.txt", what = "w", deps = ["U-1"] },
]
"#;

    /// Writes the arguments it got to `$0.<folder>.<role>`; the executor of U-1 then works only once the
    /// file `$0.go` is there. The reviewer is the session whose prompt names the verdict;
    /// a session outside a unit folder (a sub-center) gets no answer and stays.
    const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    unit=${PWD##*/}
    case "$unit" in U-?) ;; *) continue ;; esac
    case "$line" in *VERDICT*) role=reviewer ;; *) role=executor ;; esac
    printf '%s\n' "$@" > "$0.part" && mv "$0.part" "$0.$unit.$role"
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    answer='VERDICT: pass\nfine'
    if [ "$role" = executor ]; then
        waited=0
        while [ "$unit" = U-1 ] && [ ! -e "$0.go" ]; do
            waited=$((waited + 1)); [ "$waited" -lt 1200 ] || exit 1
            sleep 0.1
        done
        echo w > "$unit.txt" && git add -A &&
            git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
        answer=done
    fi
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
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

fn owner() -> Who {
    Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    }
}

/// Writes the systems `old` and `new` and the registration of `sample`, switched to `old`, into the journal.
fn seed(journal: &Path) -> R {
    let mut core = Core::open(journal)?;
    for name in ["old", "new"] {
        let rule = json!({"id": "r", "description": "d", "location": "l", "body": format!("RULE-OF-{name}")});
        let content = json!({"name": name, "logic": "l", "steps": [], "rules": [rule], "utilities": [],
            "hooks": [], "watchers": [], "counters": [], "plan_template": "t",
            "package": {"version": 1, "elements": [], "docs": []}});
        let system = json!({"seq": 0, "kind": "system_created", "project": "sample",
            "who": {"role": "center", "session": "s1"}, "data": {"system": name, "content": content}});
        core.record(serde_json::from_value::<Event>(system)?)?;
    }
    let registered = register_event(core.events_after(0), "sample", ProjectKind::Existing, owner())?;
    core.record(registered.ok_or("already registered")?.1)?;
    let store = replay(core.events_after(0).iter().map(|r| r.event())).map_err(|e| format!("{e:?}"))?;
    let switched = switch_system("sample", core.events_after(0), owner(), "old", &store);
    core.record(switched.map_err(|e| format!("{e:?}"))?)?;
    Ok(())
}

/// The arguments the stand-in wrote to `file`, once it is there.
fn arguments(file: &Path, journal: &Path) -> R<String> {
    wait_for(&file.display().to_string(), || {
        let seen = || format!("journal: {:#?}", read_all(journal).map(|read| read.events));
        file.exists().then_some(()).ok_or_else(seen)
    })?;
    Ok(std::fs::read_to_string(file)?)
}

#[test]
fn a_unit_at_work_keeps_its_system_and_the_next_one_gets_the_new() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-system-switch-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let journal = dir.join("j.jsonl");
    seed(&journal)?;
    let (served, mut link) = serve(dir)?;
    let got = |what: &str| arguments(&served.dir.join(format!("claude.{what}")), &journal);

    let executor = got("U-1.executor")?;
    let switched = link.act(&Action::SwitchSystem {
        project: "sample".into(),
        system: "new".into(),
    });
    assert!(switched.is_ok(), "{switched:?}");
    std::fs::write(served.dir.join("claude.go"), "")?;
    let next = got("U-2.executor")?;
    let reviewer = got("U-1.reviewer")?;

    for of_first in [&executor, &reviewer] {
        assert!(of_first.contains("RULE-OF-old"), "{of_first}");
        assert!(!of_first.contains("RULE-OF-new"), "{of_first}");
    }
    assert!(next.contains("RULE-OF-new"), "{next}");
    assert!(!next.contains("RULE-OF-old"), "{next}");
    let events = read_all(&journal)?.events;
    let mut events = events.iter().map(|r| r.event());
    let data = json!({"system": "new", "from": "old"});
    let switch = events.find(|e| e.kind == "project_system_switched" && e.data.as_ref() == Some(&data));
    assert_eq!(switch.map(|e| e.who.role), Some(Role::Owner));
    // Found after the switch: U-1 was still at work then, and its merge came later.
    assert!(events.any(|e| e.kind == "merged" && e.unit.as_deref() == Some("U-1")));
    Ok(())
}
