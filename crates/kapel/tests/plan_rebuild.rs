//! A served project whose plan file is gone works from the plan records of its journal (R-031).
#![cfg(unix)]

use kapel::drive::Driver;
use kapel::serve::{ServeOptions, build_driver, pages};
use kapel_core::core::Core;
use kapel_link::{Page, Query, Structure};
use std::path::{Path, PathBuf};
use std::process::Command;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "Part", parent = ["R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-1", title = "Work", files = ["a.rs"], size = 50, check = "cargo test", what = "w" }]
"#;

/// A temp folder that is removed when dropped, also when an assert fails.
struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn build(core: &mut Core, repo: &Path) -> Result<Driver, String> {
    let options = ServeOptions {
        project: repo.to_path_buf(),
        config_text: String::new(),
        claude: "claude".into(),
    };
    build_driver(core, options)
}

fn structure(core: &mut Core, driver: &Driver) -> R<Structure> {
    let query = Query::ProjectStructure {
        project: "sample".into(),
    };
    match pages(Some(driver)).page(core, &query) {
        Ok(Page::ProjectStructure(structure)) => Ok(structure),
        other => Err(format!("{other:?}").into()),
    }
}

fn plan_records(core: &Core) -> usize {
    let events = core.events_after(0).iter();
    events.filter(|r| r.event().kind.starts_with("plan_")).count()
}

#[test]
fn a_deleted_plan_file_is_served_from_the_journal() -> R {
    let dir = Dir(std::env::temp_dir().join(format!("kapel-plan-rebuild-{}", std::process::id())));
    let repo = dir.0.join("repo");
    std::fs::create_dir_all(repo.join(".kapel"))?;
    for (file, text) in [
        (".kapel/project.toml", PROJECT),
        ("plan.toml", PLAN),
        ("reqs.md", "### R-001 One\n"),
    ] {
        std::fs::write(repo.join(file), text)?;
    }
    assert!(Command::new("git").args(["init", "-q"]).arg(&repo).status()?.success());
    let mut core = Core::open(&dir.0.join("j.jsonl"))?;
    let driver = build(&mut core, &repo)?;
    let before = structure(&mut core, &driver)?;
    assert_eq!(before.parts.first().map(|part| part.works.len()), Some(1));
    let records = plan_records(&core);
    drop(driver);

    std::fs::remove_file(repo.join("plan.toml"))?;
    let driver = build(&mut core, &repo)?;
    assert_eq!(structure(&mut core, &driver)?, before);
    assert_eq!(plan_records(&core), records);

    // A file that is there and does not parse is not replaced by the journal's plan.
    std::fs::write(repo.join("plan.toml"), "wave = ")?;
    let error = build(&mut core, &repo).err();
    assert!(
        matches!(&error, Some(text) if text.starts_with("plan plan.toml")),
        "{error:?}"
    );
    Ok(())
}
