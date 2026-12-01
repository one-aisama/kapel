//! Template step evidence read from the project folder and checked for the journal (R-109, R-023).

use std::collections::BTreeMap;
use std::path::Path;

use crate::projectfiles::load_project;
use kapel_journal::{Event, Recorded, Who};
use kapel_project::description::Description;
use kapel_project::stepcheck::Evidence;
use kapel_project::steplog;
use kapel_project::template::Step;
use kapel_wire::settingslog::settings_from_events;

/// Reads and parses a file of .kapel/template/; the error names its path.
fn evidence_file<T>(repo: &Path, name: &str, parse: fn(&str) -> Result<T, toml::de::Error>) -> Result<T, String> {
    let path = repo.join(".kapel/template").join(name);
    let named = |error: String| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|error| named(error.to_string()))?;
    parse(&text).map_err(|error| named(error.to_string()))
}

/// Checks the step against the files of the project folder; returns the event for the caller to append.
pub fn record_step(project_dir: &Path, events: &[Recorded], who: Who, step: Step) -> Result<Event, String> {
    let files = load_project(project_dir)?;
    let project = files.file.name.as_str();
    let record = |evidence: Evidence| {
        steplog::record(project, events, who, &evidence)
            .map_err(|refusal| format!("step {} refused: {refusal:?}", step.label()))
    };
    match step {
        Step::Description => {
            let description = evidence_file(&files.repo, "description.toml", toml::from_str::<Description>)?;
            record(Evidence::Description(&description))
        }
        Step::Principles => {
            let parse = toml::from_str::<BTreeMap<String, Vec<String>>>;
            let mut keys = evidence_file(&files.repo, "principles.toml", parse)?;
            let principles = keys.remove("principles").filter(|_| keys.is_empty());
            let principles = principles.ok_or("principles.toml: the only key must be principles")?;
            let settings = settings_from_events(events, project).map_err(|error| error.to_string())?;
            record(Evidence::Principles {
                principles: &principles,
                code_rules: None,
                settings: &settings,
            })
        }
        _ => Err(format!("step {} is not supported yet", step.label())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::{Journal, read_all};
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;
    use kapel_project::steplog::progress;
    use std::path::PathBuf;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const FILES: [(&str, &str); 5] = [
        (
            ".kapel/project.toml",
            r#"name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }"#,
        ),
        ("plan.toml", "wave = 1\nitem = []"),
        ("requirements.md", ""),
        (
            ".kapel/template/description.toml",
            r#"task = "a list"
goal = "track"
in_scope = ["add"]
out_of_scope = ["share"]
scenarios = [{ text = "add", check = "listed" }]
constraints = ["offline"]
unclear = []"#,
        ),
        (".kapel/template/principles.toml", r#"principles = ["tests first"]"#),
    ];

    fn who() -> Who {
        Who {
            role: kapel_model::Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    /// A temp project folder with a journal of its registration; removed when dropped.
    struct Dir(PathBuf, Journal);

    impl Dir {
        fn new(tag: &str) -> Result<Self, Box<dyn std::error::Error>> {
            let root = std::env::temp_dir().join(format!("kapel-wire-steps-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(root.join(".kapel/template"))?;
            for (name, text) in FILES {
                std::fs::write(root.join(name), text)?;
            }
            let mut journal = Journal::open(&root.join("journal.jsonl"))?;
            let element = Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            };
            let package = Package {
                version: Version(1),
                elements: vec![element],
                docs: vec![],
            };
            let new = register(1, "demo", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
            journal.append(registration_event(&new, who())?)?;
            Ok(Self(root, journal))
        }

        fn events(&self) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
            Ok(read_all(&self.0.join("journal.jsonl"))?.events)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn description_then_principles_are_recorded_in_order() -> Outcome {
        let mut dir = Dir::new("order")?;
        for step in [Step::Description, Step::Principles] {
            let event = record_step(&dir.0, &dir.events()?, who(), step)?;
            dir.1.append(event)?;
        }
        assert_eq!(progress("demo", &dir.events()?).next(), Some(Step::Requirements));
        Ok(())
    }

    #[test]
    fn refused_steps_say_why() -> Outcome {
        // The file to replace (None removes it), the step, and what the error holds.
        let incomplete = "task='t'\ngoal=''\nin_scope=[]\nout_of_scope=[]\nscenarios=[]\nconstraints=[]\nunclear=[]";
        let cases = [
            (FILES[4].0, Some(FILES[4].1), Step::Principles, "Skipped"),
            (FILES[4].0, Some(FILES[4].1), Step::Stack, "not supported yet"),
            (FILES[3].0, None, Step::Description, "description.toml: "),
            (
                FILES[3].0,
                Some(incomplete),
                Step::Description,
                "CheckFailed(Description)",
            ),
        ];
        for (index, (file, text, step, expected)) in cases.into_iter().enumerate() {
            let dir = Dir::new(&format!("refused-{index}"))?;
            match text {
                Some(text) => std::fs::write(dir.0.join(file), text)?,
                None => std::fs::remove_file(dir.0.join(file))?,
            }
            let error = record_step(&dir.0, &dir.events()?, who(), step).err();
            assert!(error.as_ref().is_some_and(|e| e.contains(expected)), "{error:?}");
        }
        Ok(())
    }
}
