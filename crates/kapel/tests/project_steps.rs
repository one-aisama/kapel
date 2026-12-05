//! A new project is registered, refuses skipped steps, passes the template steps in order and then gets its first unit (R-108, R-109, R-110).
#![cfg(target_os = "linux")]

use kapel::serve::{ServeOptions, build_driver};
use kapel::wire_projectcli::{register, step};
use kapel::wire_steps::StepEnv;
use kapel_core::core::Core;
use kapel_project::card::ProjectKind;
use kapel_project::retelling::Retelling;
use kapel_project::stack::StackRecord;
use kapel_runs::local::Limiter;
use kapel_wire::buildloop::StepOutcome;
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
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
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "t", files = ["b.txt"], size = 10, check = "test -f b.txt", what = "w" }]
"#;

const REQS: &str = "### R-001 One\n- What: a thing\n- Check: test: it\n- Source: notes\n- Origin: derived\n";

/// The files of .kapel/template/ that the steps up to the skeleton read.
const TEMPLATE: [(&str, &str); 6] = [
    (
        "description.toml",
        "task = \"t\"\ngoal = \"g\"\nin_scope = [\"a\"]\nout_of_scope = [\"b\"]\nconstraints = [\"c\"]\nunclear = []\nscenarios = [{ text = \"s\", check = \"c\" }]",
    ),
    ("principles.toml", "principles = [\"tests first\"]"),
    ("retelling.toml", "number = 1\ntext = \"a thing\""),
    (
        "stack.toml",
        "context = \"c\"\noptions = [{ name = \"Rust\", comparison = \"fast\" }, { name = \"Go\", comparison = \"simple\" }]\nrecommended = 0\nconsequences = \"x\"\ndecision = { owner = { option = 0 } }",
    ),
    (
        "structure.toml",
        "[system_in_environment]\ntext = \"user\"\nbaseline = 1\n[major_parts]\ntext = \"core\"\nbaseline = 1",
    ),
    (
        "skeleton.toml",
        "build = \"true\"\nlinter = \"true\"\ntests = \"true\"\ntimeout = 60",
    ),
];

/// The reviewer is the session whose prompt names the verdict; any other prompt gets the work done.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *VERDICT*) answer='VERDICT: pass\nfine' ;;
        *)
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

/// Runs `program` with `args` in `repo`, which must succeed.
fn run(repo: &Path, program: &str, args: &[&str]) -> R {
    let output = Command::new(program).args(args).current_dir(repo).output()?;
    assert!(output.status.success(), "{program} {args:?}: {output:?}");
    Ok(())
}

/// The journal's events of `kind`, as their data.
fn data_of(core: &Core, kind: &str) -> Vec<serde_json::Value> {
    let events = core.events_after(0);
    let of_kind = events.iter().map(|r| r.event()).filter(|e| e.kind == kind);
    of_kind.map(|e| e.data.clone().unwrap_or_default()).collect()
}

/// Opens the journal, runs the driver's turns until `until` holds for a turn's results, and gives the results.
fn turns(
    journal: &Path,
    repo: &Path,
    claude: &Path,
    until: impl Fn(&[StepOutcome]) -> bool,
) -> Result<Vec<StepOutcome>, Box<dyn std::error::Error>> {
    let mut core = Core::open(journal)?;
    let config_text = "usage_assumed_percent = 10".into();
    let options = ServeOptions {
        project: repo.to_path_buf(),
        config_text,
        claude: claude.to_string_lossy().into_owned(),
    };
    let mut driver = build_driver(&mut core, options)?;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let results: Vec<_> = driver.turn(&mut core).into_iter().flatten().flatten().collect();
        if until(&results) || Instant::now() > deadline {
            return Ok(results);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_new_project_refuses_skipped_steps_passes_the_template_steps_and_gets_its_first_unit() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-project-steps-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel/template"))?;
    let files = [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", REQS),
        ("a.txt", "a\n"),
    ];
    for (file, text) in files {
        std::fs::write(repo.join(file), text)?;
    }
    for (file, text) in TEMPLATE {
        std::fs::write(repo.join(".kapel/template").join(file), text)?;
    }
    let start = "git init -q -b main && git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start";
    run(&repo, "sh", &["-c", start])?;
    let claude = dir.0.join("claude");
    // A child writes the script: no handle of this process can keep it busy when it is run.
    let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
    run(&dir.0, "sh", &["-c", write, "sh", CLAUDE, &claude.to_string_lossy()])?;
    let (journal, socket) = (dir.0.join("journal.jsonl"), dir.0.join("none.sock"));
    let env = StepEnv {
        claude: claude.to_string_lossy().into_owned(),
        limiter: Limiter::default(),
        review_timeout: Duration::from_secs(60),
    };

    let card = register(&journal, &socket, &repo, ProjectKind::New)?;
    assert_eq!(card, "project 1 sample: New, package version 2");
    let waiting = turns(&journal, &repo, &claude, |results| !results.is_empty())?;
    // A sub-center may start in the same turn.
    assert_eq!(
        waiting.last(),
        Some(&StepOutcome::AwaitingSkeleton {
            project: "sample".into()
        })
    );

    // A later step is refused at the start.
    for early in ["stack", "structure", "skeleton"] {
        let refused = step(&journal, &socket, &repo, early, &env).err();
        assert!(refused.is_some_and(|e| e.contains("refused")), "{early}");
    }
    assert!(data_of(&Core::open(&journal)?, "project_step_done").is_empty());

    // The program has no command that records the owner's word: the test writes it to the journal.
    let retelling = toml::from_str::<Retelling>(TEMPLATE[2].1)?;
    let owner_words = [
        ("view_confirmation", WordKind::View, retelling.target()),
        ("stack", WordKind::Stack, StackRecord::target().to_string()),
    ];
    let order = [
        "description",
        "principles",
        "requirements",
        "view_confirmation",
        "base_version",
        "stack",
        "structure",
        "skeleton",
    ];
    for name in order {
        if let Some((_, kind, target)) = owner_words.iter().find(|(step_name, ..)| *step_name == name) {
            let subject = Subject {
                project: "sample".into(),
                target: target.clone(),
            };
            let word = OwnerWord::new(*kind, "yes".into(), subject, 1, Some(Verdict::Yes), None, None);
            record_word(&mut Core::open(&journal)?, &word.map_err(|e| format!("{e:?}"))?)?;
        }
        step(&journal, &socket, &repo, name, &env)?;
    }

    let started = |results: &[StepOutcome]| results.iter().any(|r| matches!(r, StepOutcome::Started { .. }));
    let first = turns(&journal, &repo, &claude, started)?;
    assert!(started(&first), "{first:?}");
    let core = Core::open(&journal)?;
    let done: Vec<_> = data_of(&core, "project_step_done")
        .iter()
        .map(|d| d["step"].clone())
        .collect();
    assert_eq!(done, order);
    assert_eq!(data_of(&core, "project_registered").len(), 1);
    Ok(())
}
