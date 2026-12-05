//! A new project's skeleton gives its gate: an empty unit passes build, lint and test, and no tests command is refused (R-110).
#![cfg(target_os = "linux")]

use kapel::gatejob::spawn_gate;
use kapel::projectfiles::load_project;
use kapel::unitdirs::main_tip;
use kapel::wire_projectcli::{register, step};
use kapel::wire_steps::StepEnv;
use kapel_core::core::Core;
use kapel_project::card::ProjectKind;
use kapel_project::retelling::Retelling;
use kapel_project::stack::StackRecord;
use kapel_runs::local::{Limiter, Step};
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

type R = Result<(), Box<dyn std::error::Error>>;

const PROJECT: &str = "name = \"sample\"\nplan = \"plan.toml\"\nrequirements = \"reqs.md\"\nmain_branch = \"main\"\nunits_folder = \"../units\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\ngate = []\nroles.executor = { model = \"m1\", effort = \"low\" }\nroles.reviewer = { model = \"m1\", effort = \"low\" }\n";

const PLAN: &str = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-001\"], wave = 1 }]\nunit = []\n";

const REQS: &str = "### R-001 One\n- What: a thing\n- Check: test: it\n- Source: notes\n- Origin: derived\n";

/// The template files before the skeleton: the stand-in claude writes nothing, the steps read these.
const TEMPLATE: [(&str, &str); 5] = [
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
];

/// Plain shell commands of two stacks, Rust and Node.
const STACKS: [(&str, &str); 2] = [
    (
        "rust",
        "build = \"true\"\nlinter = \"true\"\ntests = \"true\"\ntimeout = 60",
    ),
    (
        "node",
        "build = \"echo b\"\nlinter = \"echo l\"\ntests = \"echo t\"\ntimeout = 60",
    ),
];

/// The stand-in claude: a reviewer passes, any other session ends its turn.
const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in *VERDICT*) answer='VERDICT: pass\nfine' ;; *) answer=done ;; esac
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

/// A committed project folder in `dir` whose skeleton.toml holds `skeleton`.
fn project(dir: &Path, skeleton: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".kapel/template"))?;
    let files = [(".kapel/project.toml", PROJECT), ("plan.toml", PLAN), ("reqs.md", REQS)];
    for (file, text) in files.into_iter().chain([(".kapel/template/skeleton.toml", skeleton)]) {
        std::fs::write(repo.join(file), text)?;
    }
    for (file, text) in TEMPLATE {
        std::fs::write(repo.join(".kapel/template").join(file), text)?;
    }
    let start = "git init -q -b main && git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start";
    run(&repo, "sh", &["-c", start])?;
    Ok(repo)
}

#[test]
fn an_empty_unit_passes_the_gate_derived_from_the_skeleton_of_each_stack() -> R {
    for (stack, skeleton) in STACKS {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-skeleton-gate-{stack}-{}", std::process::id())));
        let repo = project(&dir.0, skeleton)?;
        let claude = dir.0.join("claude");
        let path = claude.to_string_lossy().into_owned();
        run(
            &dir.0,
            "sh",
            &["-c", r#"printf '%s' "$1" > "$2" && chmod +x "$2""#, "sh", CLAUDE, &path],
        )?;
        let (journal, socket) = (dir.0.join("journal.jsonl"), dir.0.join("none.sock"));
        let env = StepEnv {
            claude: path,
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(60),
        };
        register(&journal, &socket, &repo, ProjectKind::New)?;
        let retelling = toml::from_str::<Retelling>(TEMPLATE[2].1)?;
        let words = [
            ("view_confirmation", WordKind::View, retelling.target()),
            ("stack", WordKind::Stack, StackRecord::target().to_string()),
        ];
        let order = "description principles requirements view_confirmation base_version stack structure skeleton";
        for name in order.split(' ') {
            if let Some((_, kind, target)) = words.iter().find(|(word, ..)| *word == name) {
                let subject = Subject {
                    project: "sample".into(),
                    target: target.clone(),
                };
                let word = OwnerWord::new(*kind, "yes".into(), subject, 1, Some(Verdict::Yes), None, None);
                record_word(&mut Core::open(&journal)?, &word.map_err(|e| format!("{e:?}"))?)?;
            }
            step(&journal, &socket, &repo, name, &env)?;
        }

        let files = load_project(&repo)?;
        let gate: Vec<_> = files.file.gate.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(gate, ["build", "lint", "test"], "{stack}");
        let steps = files.file.gate.iter().map(|s| Step {
            name: s.name.clone(),
            run: s.run.clone(),
            heavy: s.heavy,
            timeout_secs: s.timeout,
        });
        let tip = main_tip(&repo, "main").ok_or("no tip")?;
        let (units, project) = (files.units.clone(), files.file.name.clone());
        let thread = spawn_gate(
            repo,
            units,
            "U-empty".into(),
            tip,
            steps.collect(),
            Limiter::default(),
            project,
            Default::default(),
        );
        let ran = thread.join().map_err(|_| "gate thread")?;
        assert!(ran.gate.steps.iter().all(|s| s.exit == Some(0)), "{stack}: {ran:?}");
    }
    Ok(())
}

#[test]
fn a_skeleton_without_a_tests_command_is_refused_at_load() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-skeleton-refused-{}", std::process::id())));
    let repo = project(&dir.0, "build = \"true\"\nlinter = \"true\"\ntests = \"\"")?;
    assert!(load_project(&repo).is_err_and(|e| e.contains("skeleton.toml")));
    Ok(())
}
