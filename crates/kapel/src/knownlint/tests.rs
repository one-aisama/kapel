//! The Skeleton step records the linter findings and the gate judges by them.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use kapel_core::core::Core;
use kapel_gate::knownfindings::KnownFindings;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::template::Step as Stage;
use kapel_runs::local::{Limiter, Step};
use kapel_wire::knownredlog::{known_findings, linter_command, record_baseline_findings};

use super::LINT_CHECK;
use crate::findingsjournal::Told;
use crate::gatejob::{quarantined, spawn_gate_telling};
use crate::skeletonknown::event_of;
use crate::wire_skeleton::tests::commit_skeleton;
use crate::wire_steps::tests::skeleton_dir;
use crate::wire_steps::{StepEnv, record_step_journaled};

type Outcome = Result<(), Box<dyn std::error::Error>>;

const COMMAND: &str = "cat report.txt; exit 1";

fn ruff(findings: &[(&str, u32)]) -> String {
    let blocks = findings.iter().map(|(head, line)| {
        format!("{head}\n --> app.py:{line}:1\n  |\n{line} | import os\n  | ^^\n  |\nhelp: Remove it\n\n")
    });
    format!("{}Found {} errors.\n", blocks.collect::<String>(), findings.len())
}

const DICT: &str = "UP035 `typing.Dict` is deprecated, use `dict` instead";
const OS: &str = "F401 [*] `os` imported but unused";
const SYS: &str = "F401 [*] `sys` imported but unused";

fn git(repo: &Path, args: &[&str]) -> std::io::Result<String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(repo);
    command.args(["-c", "user.name=test", "-c", "user.email=test@example.invalid"]);
    command.args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]);
    let output = command.args(args).output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[test]
fn a_unit_is_judged_by_the_findings_it_adds_to_the_recorded_ones() -> Outcome {
    let (dir, events) = skeleton_dir("known-lint", ProjectKind::Existing, Vec::new())?;
    let repo = dir.0.as_path();
    std::fs::write(repo.join("app.py"), "import os\n")?;
    std::fs::write(repo.join("report.txt"), ruff(&[(DICT, 3), (OS, 1)]))?;
    commit_skeleton(repo, ["true", COMMAND, "true"])?;
    let base = git(repo, &["rev-parse", "HEAD"])?;
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let env = StepEnv {
        claude: "claude".into(),
        limiter: Limiter::default(),
        review_timeout: Duration::from_secs(1),
    };
    let mut journal = Vec::new();
    let to = (&mut journal, &mut Vec::new());
    record_step_journaled(repo, &events, who, Stage::Skeleton, &env, to)?;
    let kinds: Vec<&str> = journal.iter().map(|event| event.kind.as_str()).collect();
    assert_eq!(kinds, ["known_findings_recorded", "plan_change"]);
    assert_eq!(journal[1].data["title"], "Fix known red: linter");

    let store = crate::testdir::TestDir::new("knownlint", "gate")?;
    let units = store.join("units");
    std::fs::create_dir_all(&units)?;
    let mut core = Core::open(&store.join("j.jsonl"))?;
    for recorded in &events {
        core.record(recorded.event().clone())?;
    }
    for new in journal {
        let seq = core.next_seq()?;
        core.record(event_of(new, seq))?;
    }
    record_baseline_findings(
        &mut core,
        "demo",
        &base,
        &["scan".to_owned()],
        &KnownFindings::default(),
    )?;
    let known = known_findings(core.events_after(0), "demo");
    assert!(known.covers(LINT_CHECK));
    assert_eq!(known.entries().len(), 2);
    assert_eq!(linter_command(core.events_after(0), "demo").as_deref(), Some(COMMAND));

    let green = "step lint: only known findings";
    let added = format!("step lint: new findings: app.py:9 {SYS}");
    let renamed = "step style: only known findings";
    let cases = [
        ("lint", ruff(&[(DICT, 30), (OS, 12)]), Some(0), Some(green)),
        ("lint", ruff(&[(DICT, 3), (OS, 1), (SYS, 9)]), Some(1), Some(&*added)),
        ("lint", ruff(&[(OS, 1)]), Some(0), Some(green)),
        ("style", ruff(&[(OS, 2)]), Some(0), Some(renamed)),
        ("lint", "app.py: the linter crashed\n".to_owned(), Some(1), None),
    ];
    for (number, (name, report, exit, note)) in cases.into_iter().enumerate() {
        git(repo, &["reset", "-q", "--hard", &base])?;
        std::fs::write(repo.join("app.py"), format!("import os\n# {number}\n"))?;
        std::fs::write(repo.join("report.txt"), &report)?;
        git(repo, &["commit", "-q", "-a", "-m", "unit"])?;
        let commit = git(repo, &["rev-parse", "HEAD"])?;
        std::fs::write(units.join("U-1.base"), &base)?;
        let step = Step {
            name: name.to_owned(),
            run: COMMAND.to_owned(),
            heavy: false,
            timeout_secs: 30,
        };
        let (to, from) = std::sync::mpsc::channel();
        let thread = spawn_gate_telling(
            repo.to_path_buf(),
            units.clone(),
            "U-1".to_owned(),
            commit,
            vec![step],
            Limiter::default(),
            "demo".to_owned(),
            Arc::default(),
            None,
            Default::default(),
            Some(to),
            None,
            Default::default(),
            quarantined(core.events_after(0), "demo"),
        );
        let gate = thread.join().map_err(|_| "the gate thread panicked")?.gate;
        let got: Vec<_> = gate.steps.iter().map(|one| one.exit).collect();
        assert_eq!(got, [exit], "{report}");
        let notes: Vec<_> = from
            .try_iter()
            .filter_map(|told| match told {
                Told::Findings(told) if told.check == "known red" => told.findings.into_iter().next(),
                _ => None,
            })
            .map(|one| one.text)
            .collect();
        assert_eq!(notes, Vec::from_iter(note.map(str::to_owned)), "{report}");
    }
    Ok(())
}
