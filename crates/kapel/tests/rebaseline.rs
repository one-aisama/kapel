//! `kapel baseline` makes baseline 2 of a changed requirement with its what and why and refuses a repeat (R-028).
#![cfg(target_os = "linux")]

use kapel::wire_register::register_event;
use kapel_journal::{Event, Journal, Who, read_all};
use kapel_project::baselinelog::entries;
use kapel_project::card::ProjectKind;
use kapel_project::steplog::step_event;
use kapel_project::template::Step;
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = "name = \"demo\"\nplan = \"plan.toml\"\nrequirements = \"reqs.md\"\nmain_branch = \"main\"\nunits_folder = \"units\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\ngate = [{ name = \"a\", run = \"true\", timeout = 60 }]\nroles.executor = { model = \"m1\", effort = \"low\" }\nroles.reviewer = { model = \"m1\", effort = \"low\" }\n";
const REQS: &str = "### R-001 One\n- What: a thing\n- Check: test: it\n- Source: notes\n- Origin: derived\n";
const CLAUDE: &str = "#!/bin/sh\nwhile read -r line; do\ncase \"$line\" in *'\"type\":\"user\"'*) ;; *) continue ;; esac\nprintf '%s\\n' '{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m1\",\"capabilities\":[]}'\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"s\",\"result\":\"VERDICT: pass\"}'\ndone\n";

fn baseline(dir: &std::path::Path, what: &str) -> Result<Output, Box<dyn std::error::Error>> {
    let path = format!("{}:{}", dir.join("bin").display(), std::env::var("PATH")?);
    let mut command = Command::new(env!("CARGO_BIN_EXE_kapel"));
    command.args(["baseline", "--project", "proj", "--what", what, "--why", "needed"]);
    command.args(["--journal", "j.jsonl", "--socket", "s.sock"]);
    Ok(command.current_dir(dir).env("PATH", path).env("HOME", dir).output()?)
}

#[test]
fn baseline_two_is_made_from_a_changed_requirement_and_a_repeat_is_refused() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-rebaseline-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("bin"))?;
    std::fs::create_dir_all(dir.join("proj/.kapel"))?;
    std::fs::write(dir.join("bin/claude"), CLAUDE)?;
    std::fs::set_permissions(dir.join("bin/claude"), std::fs::Permissions::from_mode(0o755))?;
    std::fs::write(dir.join("proj/.kapel/project.toml"), PROJECT)?;
    std::fs::write(
        dir.join("proj/plan.toml"),
        "wave = 1\n[[item]]\nid = \"P-001\"\ntitle = \"t\"\nwave = 1\n",
    )?;
    std::fs::write(dir.join("proj/reqs.md"), REQS)?;
    let who = Who {
        role: kapel_model::Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let mut journal = Journal::open(&dir.join("j.jsonl"))?;
    let (_, registered) = register_event(&[], "demo", ProjectKind::New, who.clone())?.ok_or("registered")?;
    journal.append(Event { seq: 1, ..registered })?;
    let steps: Vec<_> = Step::all()
        .into_iter()
        .take_while(|s| *s != Step::BaseVersion)
        .collect();
    for (seq, step) in (2..).zip(steps.iter().copied().chain([Step::BaseVersion])) {
        let mut event = step_event("demo", step, who.clone());
        event.seq = seq;
        let sha = format!("{:x}", Sha256::digest(REQS));
        if step == Step::BaseVersion {
            event.data = Some(serde_json::json!({ "step": step, "baseline": 1, "requirements_sha256": sha }));
        }
        journal.append(event)?;
    }
    drop(journal);
    std::fs::write(dir.join("proj/reqs.md"), REQS.replace("a thing", "a better thing"))?;
    let made = baseline(&dir, "better")?;
    assert!(
        String::from_utf8_lossy(&made.stdout).contains("baseline 2 made"),
        "{made:?}"
    );
    let events = read_all(&dir.join("j.jsonl"))?.events;
    let last = entries("demo", &events).pop().ok_or("entry")?;
    assert_eq!(
        (last.number, last.what.as_str(), last.why.as_str()),
        (2, "better", "needed")
    );
    let again = baseline(&dir, "again")?;
    assert!(!again.status.success() && String::from_utf8_lossy(&again.stderr).contains("unchanged"));
    drop(std::fs::remove_dir_all(&dir));
    Ok(())
}
