//! The project's own code rules reach the executor's starting prompt in a local run (R-095);
//! a rules core over its limit and a duplicated rule are journaled red (R-085, R-086).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel_core::core::Core;
use kapel_env::violation::{FoundBy, Violation};
use kapel_wire::keeperwire::after_violation;
use kapel_wire::violation::record_violation;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

type R = Result<(), Box<dyn std::error::Error>>;

/// The upper limit of every wait: generous, so a loaded machine does not decide the outcome.
const LIMIT: Duration = Duration::from_secs(120);

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
code_rules = ["rules.json"]
gate = [{ name = "a", run = "test -f a.txt", timeout = 60 }]
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

const RULES: &str =
    r#"[{"id": "own-1", "scope": "project_only", "text": "Never frobnicate the widgets.", "check": "true"}]"#;

/// Saves every line it reads, and its arguments, to the file named by its first argument.
const CLAUDE: &str = r#"#!/bin/sh
out="$1"
echo "$@" >> "$out"
while read -r line; do
    echo "$line" >> "$out"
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
fn git(repo: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    git.arg("-C").arg(repo);
    git.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@localhost",
        "-c",
        "commit.gpgsign=false",
    ]);
    let status = git.args(args).status();
    assert!(status.is_ok_and(|s| s.success()), "git {args:?}");
}

#[test]
fn the_executor_prompt_holds_the_project_rule() -> R {
    // Declared first: it is removed after the driver has killed its sessions.
    let dir = Dir(std::env::temp_dir().join(format!("kapel-rules-run-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("rules.json", RULES),
        ("a.txt", "a\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    // Outside the unit folder, so the stand-in's record is not part of any commit.
    let saved = dir.0.join("saved.txt");
    let claude = dir.0.join("claude");
    let script = CLAUDE.replace("out=\"$1\"", &format!("out='{}'", saved.display()));
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    let mut sh = Command::new("sh");
    sh.args(["-c", write, "sh", &script]).arg(&claude);
    assert!(sh.status()?.success());

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    let options = ServeOptions {
        project: repo,
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let deadline = Instant::now() + LIMIT;
    let seen = || std::fs::read_to_string(&saved).unwrap_or_default();
    while !seen().contains("Never frobnicate the widgets.") && Instant::now() < deadline {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(seen().contains("Never frobnicate the widgets."), "saved: {}", seen());
    Ok(())
}

/// Serves a project with the given extra settings and rules files; runs turns until an event of `kind` is journaled; gives the data of the latest event of `kind`.
fn served(
    name: &str,
    extra: &str,
    files: &[(&str, &str)],
    kind: &str,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    Ok(served_events(name, extra, files, kind, "", 1)?
        .iter()
        .rev()
        .find(|e| e.kind == kind)
        .and_then(|e| e.data.clone())
        .unwrap_or_default())
}

/// Serves a project as above (journal seeded with a rule the keeper accepted with check `accepted`, if any) until an event of kind `stop` is journaled, for [`LIMIT`] at most; gives the journal's events.
fn served_events(
    name: &str,
    extra: &str,
    files: &[(&str, &str)],
    stop: &str,
    accepted: &str,
    starts: usize,
) -> Result<Vec<kapel_journal::Event>, Box<dyn std::error::Error>> {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-rules-{name}-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    let names: Vec<String> = files.iter().map(|(name, _)| format!("{name:?}")).collect();
    let project = PROJECT.replace("[\"rules.json\"]", &format!("[{}]", names.join(", "))) + extra;
    let plan = PLAN.replace("U-1", "U-2");
    let own = [
        (".kapel/project.toml", project.as_str()),
        ("plan.toml", &plan),
        ("reqs.md", "### R-001 One\n- What: a thing\n"),
        ("a.txt", "a\n"),
    ];
    for (file, text) in own.iter().chain(files) {
        std::fs::write(repo.join(file), text)?;
    }
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    let claude = dir.0.join("claude");
    let work = "echo b > b.txt && git add -A && git -c user.name=t -c user.email=t@localhost commit -qm work";
    let script = format!(
        "#!/bin/sh\nwhile read -r l; do case \"$l\" in *'\"type\":\"user\"'*) ;; *) continue ;; esac\n{work}\nprintf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s\",\"model\":\"m1\",\"capabilities\":[]}}' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"s\",\"result\":\"VERDICT: pass\\nVIOLATED: own-1 | b.txt\"}}'\ndone\n"
    );
    let mut sh = Command::new("sh");
    sh.args(["-c", r#"printf '%s' "$1" > "$2" && chmod +x "$2""#, "sh", &script])
        .arg(&claude);
    assert!(sh.status()?.success());
    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    for _ in 0..2 * usize::from(!accepted.is_empty()) {
        let found = Violation::new("seeded", "a.txt", "executor", FoundBy::Review).map_err(|e| format!("{e:?}"))?;
        record_violation(&mut core, "sample", &found)?;
        after_violation(&mut core, "sample", "seeded", Some(accepted))?;
    }
    let options = || ServeOptions {
        project: repo.clone(),
        config_text: "usage_assumed_percent = 10".into(),
        claude: claude.to_string_lossy().into_owned(),
    };
    for _ in 1..starts {
        drop(build_driver(&mut core, options())?);
    }
    let mut driver = build_driver(&mut core, options())?;
    let end = Instant::now() + LIMIT;
    while Instant::now() < end && !core.events_after(0).iter().any(|r| r.event().kind == stop) {
        drop(driver.turn(&mut core));
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(core.events_after(0).iter().map(|r| r.event().clone()).collect())
}

#[test]
fn a_rule_in_two_files_is_red_naming_both() -> R {
    let text =
        |id: &str| format!(r#"[{{"id": "{id}", "scope": "project_only", "text": "Never frobnicate the widgets."}}]"#);
    let (one, two) = (text("r-1"), text("r-2"));
    let files = [("rules.json", one.as_str()), ("more.json", two.as_str())];
    let home = served("dup", "", &files, "rules_one_home_checked")?;
    let named = home["findings"].to_string();
    assert!(
        home["red"] == true && named.contains("rules.json") && named.contains("more.json"),
        "{home}"
    );
    Ok(())
}

#[test]
fn a_limit_of_one_records_a_red_core() -> R {
    let core = served(
        "limit",
        "rules_core_limit = 1\n",
        &[("rules.json", RULES)],
        "rules_core_checked",
    )?;
    assert!(core["red"] == true && core["limit"] == 1, "{core}");
    Ok(())
}

#[test]
fn a_rule_in_two_files_keeps_the_unit_from_done() -> R {
    let text =
        |id: &str| format!(r#"[{{"id": "{id}", "scope": "project_only", "text": "Never frobnicate the widgets."}}]"#);
    let (one, two) = (text("r-1"), text("r-2"));
    let files = [("rules.json", one.as_str()), ("more.json", two.as_str())];
    let events = served_events("nodone", "", &files, "gate_result", "", 1)?;
    let gate = events
        .iter()
        .find(|e| e.kind == "gate_result" && e.unit.as_deref() == Some("U-2"));
    let data = gate.and_then(|e| e.data.clone()).unwrap_or_default();
    assert!(data["outcome"] == "red", "{data}");
    assert!(data["failed_steps"].to_string().contains("rules one home"), "{data}");
    assert!(
        !events
            .iter()
            .any(|e| e.kind == "status" && e.data.as_ref().is_some_and(|d| d["status"] == "merged"))
    );
    Ok(())
}

#[test]
fn a_reported_violation_is_journaled_and_planned() -> R {
    let events = served_events("violated", "", &[("rules.json", RULES)], "rule_item_added", "", 1)?;
    let kind = |kind: &str| events.iter().find(|e| e.kind == kind).and_then(|e| e.data.clone());
    assert!(
        kind("rule_violated").is_some_and(|d| d["rule"] == "own-1"),
        "{events:?}"
    );
    assert!(kind("rule_item_added").is_some_and(|d| d["parent"] == json!(["own-1"])));
    let changed = events
        .iter()
        .filter(|e| e.kind == "plan_change")
        .filter_map(|e| e.data.as_ref());
    let item = kind("rule_item_added").map(|d| d["item"].clone());
    let added = changed.filter(|d| Some(&d["item"]) == item.as_ref());
    assert!(added.into_iter().any(|d| d["parent"] == json!(["own-1"])), "{events:?}");
    Ok(())
}

#[test]
fn an_accepted_failing_check_keeps_the_unit_from_done() -> R {
    let events = served_events("keeper", "", &[("rules.json", RULES)], "gate_result", "false", 1)?;
    let gate = events
        .iter()
        .find(|e| e.kind == "gate_result" && e.unit.as_deref() == Some("U-2"));
    let data = gate.and_then(|e| e.data.clone()).unwrap_or_default();
    assert!(data["outcome"] == "red", "{data}");
    assert!(
        data["failed_steps"].to_string().contains("rules keeper seeded"),
        "{data}"
    );
    let merged =
        |e: &&kapel_journal::Event| e.kind == "status" && e.data.as_ref().is_some_and(|d| d["status"] == "merged");
    assert!(events.iter().find(merged).is_none());
    Ok(())
}

const MARKED: &str =
    r#"[{"id": "own-1", "scope": "project_only", "text": "Never frobnicate the widgets.", "no_exceptions": true}]"#;

/// The `rules_placement_warned` data journaled when the project is started `starts` times.
fn warned(name: &str, rules: &str, starts: usize) -> Result<Vec<serde_json::Value>, Box<dyn std::error::Error>> {
    let events = served_events(name, "", &[("rules.json", rules)], "rules_one_home_checked", "", starts)?;
    let kind = events.iter().filter(|e| e.kind == "rules_placement_warned");
    Ok(kind.filter_map(|e| e.data.clone()).collect())
}

#[test]
fn a_text_rule_without_exceptions_is_warned() -> R {
    let data = warned("marked", MARKED, 1)?;
    assert_eq!(data, [json!({ "rule": "own-1", "warning": "convert to a guard" })]);
    Ok(())
}

#[test]
fn a_rule_without_the_mark_is_not_warned() -> R {
    assert!(warned("unmarked", RULES, 1)?.is_empty());
    Ok(())
}

#[test]
fn a_second_start_does_not_warn_again() -> R {
    assert_eq!(warned("twice", MARKED, 2)?.len(), 1);
    Ok(())
}
