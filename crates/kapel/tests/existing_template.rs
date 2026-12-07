//! The first template steps of an added ordinary repository pass up to the base version (R-111, R-109).
#![cfg(target_os = "linux")]

use kapel::firststart::prepare;
use kapel::wire_basereview::recovered_view_word;
use kapel::wire_register::register_in;
use kapel::wire_steps::{StepEnv, record_step};
use kapel_core::core::Core;
use kapel_journal::{Event, Who};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::retelling::Retelling;
use kapel_project::template::Step;
use kapel_runs::local::Limiter;
use kapel_system::shipped::DEFAULT_SYSTEM;
use kapel_wire::word::record_word;
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

type R = Result<(), Box<dyn std::error::Error>>;

const RETELLING: &str = "number = 1\ntext = \"a thing\"";

/// What the creation session writes into the project folder.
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
        "[[req]]\nid = \"R-001\"\ntext = \"a thing\"\nmark = \"confirmed\"\ncode = [\"src/main.rs\"]\n",
    ),
    (".kapel/template/retelling.toml", RETELLING),
];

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

#[test]
fn an_added_repository_passes_the_template_steps_up_to_the_base_version() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-existing-template-{}", std::process::id())));
    let repo = dir.0.join("ordinary");
    write(&repo, "src/main.rs", "fn main() {}\n")?;
    let start = "git init -q -b main && git add -A && git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start";
    let made = Command::new("sh").args(["-c", start]).current_dir(&repo).output()?;
    assert!(made.status.success(), "{made:?}");

    let mut core = Core::open(&dir.0.join("journal.jsonl"))?;
    prepare(&mut core)?;
    register_in(&mut core, &repo, ProjectKind::Existing)?;
    let created = json!({"seq": 0, "kind": "project_created", "project": "ordinary",
        "who": {"role": "owner"}, "data": {"name": "ordinary", "connection": "a", "device": "local",
        "folder": repo, "extra_connections": [], "extra_devices": [], "system": DEFAULT_SYSTEM}});
    core.record(serde_json::from_value::<Event>(created)?)?;
    for (file, text) in FILES {
        write(&repo, file, text)?;
    }

    let env = StepEnv {
        claude: "false".into(),
        limiter: Limiter::default(),
        review_timeout: Duration::from_secs(60),
    };
    let who = Who {
        role: Role::Program,
        session: None,
        env: None,
        model: None,
    };
    let pass = |core: &mut Core, step| -> R {
        let event = record_step(&repo, core.events_after(0), who.clone(), step, &env)?;
        core.record(event)?;
        Ok(())
    };
    for step in [Step::Description, Step::Principles, Step::Requirements] {
        pass(&mut core, step)?;
    }
    assert!(pass(&mut core, Step::ViewConfirmation).is_err());
    assert!(recovered_view_word(core.events_after(0), "ordinary", &repo).is_err());
    let subject = Subject {
        project: "ordinary".into(),
        target: toml::from_str::<Retelling>(RETELLING)?.target(),
    };
    let word = OwnerWord::new(WordKind::View, "yes".into(), subject, 1, Some(Verdict::Yes), None, None);
    record_word(&mut core, &word.map_err(|e| format!("{e:?}"))?)?;
    pass(&mut core, Step::ViewConfirmation)?;
    assert_eq!(recovered_view_word(core.events_after(0), "ordinary", &repo), Ok(()));
    Ok(())
}
