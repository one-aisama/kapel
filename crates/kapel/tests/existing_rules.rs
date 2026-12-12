//! The old rules of an added repository become checks, kept rules and a held outdated rule (R-114).
#![cfg(target_os = "linux")]

use kapel::firststart::prepare;
use kapel::wire_projectcli::step as cli_step;
use kapel::wire_register::register_in;
use kapel::wire_steps::StepEnv;
use kapel_core::core::Core;
use kapel_journal::Event;
use kapel_project::card::ProjectKind;
use kapel_project::retelling::Retelling;
use kapel_project::rulesort::Place;
use kapel_runs::local::Limiter;
use kapel_system::shipped::DEFAULT_SYSTEM;
use kapel_wire::rulesortlog::{RemoveError, remove_outdated};
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

type R = Result<(), Box<dyn std::error::Error>>;

/// What the creation session writes into the project folder up to View confirmation.
const FILES: [(&str, &str); 5] = [
    (
        ".kapel/template/description.toml",
        "task = \"t\"\ngoal = \"g\"\nin_scope = [\"a\"]\nout_of_scope = [\"b\"]\nconstraints = [\"c\"]\nunclear = []\nscenarios = [{ text = \"s\", check = \"c\" }]",
    ),
    (".kapel/template/principles.toml", "principles = [\"tests first\"]"),
    (
        "docs/requirements.md",
        "### R-001 One\n- What: a thing\n- Check: test: it\n- Source: notes\n- Origin: derived\n\
        Gap: functional suitability\nGap: performance efficiency\nGap: compatibility\nGap: interaction capability\nGap: reliability\nGap: security\nGap: maintainability\nGap: flexibility\nGap: safety\n",
    ),
    (
        ".kapel/recovered.toml",
        "[[req]]\nid = \"RC-001\"\nrequirement = \"R-001\"\ntext = \"a thing\"\nmark = \"confirmed\"\ncode = [\"src/main.rs\"]\n",
    ),
    (".kapel/template/retelling.toml", RETELLING),
];

const RETELLING: &str = "number = 1\ntext = \"a list\"\n";

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn write(repo: &Path, file: &str, text: &str) -> R {
    let path = repo.join(file);
    std::fs::create_dir_all(path.parent().ok_or("no parent")?)?;
    Ok(std::fs::write(path, text)?)
}

/// Rules 0 to 2 are mechanical; rule 9 is outdated and carries the owner's view.
fn old_rules() -> String {
    (0..10)
        .map(|n| {
            format!(
                "[[rule]]\nid = \"r{n}\"\ntext = \"one line\"\nno_exceptions = false\n\
                 checkable_after_fact = {}\njudgment = {}\noutdated = {}\nowner_view = {}\n",
                n < 3,
                n >= 3,
                n == 9,
                n == 9
            )
        })
        .collect()
}

#[test]
fn the_old_rules_of_an_added_repository_are_sorted_when_its_view_is_confirmed() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-existing-rules-{}", std::process::id())));
    let repo = dir.0.join("ordinary");
    write(&repo, "src/main.rs", "fn main() {}\n")?;
    let start = "git init -q -b main && git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start";
    let made = Command::new("sh").args(["-c", start]).current_dir(&repo).output()?;
    assert!(made.status.success(), "{made:?}");

    let journal = dir.0.join("journal.jsonl");
    let mut core = Core::open(&journal)?;
    prepare(&mut core)?;
    register_in(&mut core, &repo, ProjectKind::Existing)?;
    let created = json!({"seq": 0, "kind": "project_created", "project": "ordinary",
        "who": {"role": "owner"}, "data": {"name": "ordinary", "connection": "a", "device": "local",
        "folder": repo, "extra_connections": [], "extra_devices": [], "system": DEFAULT_SYSTEM}});
    core.record(serde_json::from_value::<Event>(created)?)?;
    for (file, text) in FILES {
        write(&repo, file, text)?;
    }
    write(&repo, ".kapel/old-rules.toml", &old_rules())?;
    drop(core);

    let env = StepEnv {
        claude: "false".into(),
        limiter: Limiter::default(),
        review_timeout: Duration::from_secs(60),
    };
    let socket = dir.0.join("none.sock");
    for name in ["description", "principles", "requirements"] {
        cli_step(&journal, &socket, &repo, name, &env)?;
    }
    let mut core = Core::open(&journal)?;
    assert!(
        core.events_after(0)
            .iter()
            .all(|r| r.event().kind != "rule_sorted" && r.event().kind != "plan_change")
    );
    let subject = Subject {
        project: "ordinary".into(),
        target: toml::from_str::<Retelling>(RETELLING)?.target(),
    };
    let word = OwnerWord::new(WordKind::View, "yes".into(), subject, 1, Some(Verdict::Yes), None, None);
    record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
    drop(core);
    cli_step(&journal, &socket, &repo, "view_confirmation", &env)?;

    let mut core = Core::open(&journal)?;
    let data = |kind: &str| -> Vec<Value> {
        let events = core.events_after(0).iter().map(|r| r.event());
        events
            .filter(|e| e.kind == kind)
            .filter_map(|e| e.data.clone())
            .collect()
    };
    let sorted = data("rule_sorted");
    let places: Vec<&Value> = sorted.iter().map(|d| &d["place"]).collect();
    assert_eq!(places.len(), 10);
    assert!(places[..3].iter().all(|p| *p == "Check"), "{places:?}");
    assert!(places[3..9].iter().all(|p| *p == "Core" || *p == "Skill"), "{places:?}");
    assert_eq!(places[9], "Outdated { removable_without_word: false }");

    let items = data("plan_change");
    assert_eq!(items.len(), 3);
    for (n, item) in items.iter().enumerate() {
        assert_eq!(item["parent"], json!(["kapel:R-114"]));
        assert_eq!(item["title"], format!("Make a check of the rule r{n}: one line"));
    }

    assert!(data("rule_removed").is_empty());
    let held = Place::Outdated {
        removable_without_word: false,
    };
    let removed = remove_outdated(&mut core, "ordinary", "r9", &held, None);
    assert!(matches!(removed, Err(RemoveError::NeedsWord(_))), "{removed:?}");
    Ok(())
}
