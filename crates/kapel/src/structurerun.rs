//! The Structure step run again after a new baseline: its event and the notice for the creation session (R-028, R-046).

use crate::projectfiles::load_project_or;
use crate::structurestale::{Stale, stale};
use crate::wire_steps::evidence_file;
use kapel_journal::{Event, Recorded, Who};
use kapel_project::steplog::step_event;
use kapel_project::structure::Structure;
use kapel_project::template::Step;
use kapel_wire::planrebuild::from_journal;
use std::path::Path;

/// The kind of the event that says the structure follows a baseline.
pub const KIND: &str = "structure_updated";

/// The event when the structure is stale and its file holds both diagrams tied to the current baseline.
pub fn rerun(project_dir: &Path, events: &[Recorded], who: Who) -> Result<Option<Event>, String> {
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name.as_str();
    let Some(stale) = stale(project, events) else {
        return Ok(None);
    };
    let structure = evidence_file(&files.repo, "structure.toml", toml::from_str::<Structure>)?;
    if !structure.missing().is_empty() || !structure.tied_to(stale.baseline) {
        return Ok(None);
    }
    let data = serde_json::json!({ "baseline": stale.baseline, "requirements": stale.requirements });
    Ok(Some(Event {
        kind: KIND.to_string(),
        data: Some(data),
        ..step_event(project, Step::Structure, who)
    }))
}

/// Tells the creation session what to redo: the changed requirements and the baseline to tie the diagrams to.
pub fn notice(stale: &Stale) -> String {
    let ids: Vec<String> = stale.requirements.iter().map(|id| format!("R-{id:03}")).collect();
    let changed = if ids.is_empty() {
        "none named".to_string()
    } else {
        ids.join(", ")
    };
    let baseline = stale.baseline;
    format!(
        "The requirements changed in baseline {baseline} (changed: {changed}). \
         Update the structure diagrams and tie both to baseline {baseline} in .kapel/template/structure.toml."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structurestale::tests::{baseline, setup};
    use crate::viewpending::view_why;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: kapel_model::Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    fn write(dir: &Path, structure_baseline: u32) -> R {
        write_text(dir, structure_baseline, "d")
    }

    fn write_text(dir: &Path, structure_baseline: u32, text: &str) -> R {
        std::fs::create_dir_all(dir.join(".kapel/template"))?;
        let project = "name = \"p\"\nplan = \"plan.toml\"\nrequirements = \"r.md\"\nmain_branch = \"main\"\nunits_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\nroles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let diagram = format!("text = \"{text}\"\nbaseline = {structure_baseline}");
        let structure = format!("[system_in_environment]\n{diagram}\n[major_parts]\n{diagram}");
        for (name, text) in [
            (".kapel/project.toml", project),
            ("plan.toml", "wave = 1"),
            ("r.md", ""),
            (".kapel/template/structure.toml", &structure),
        ] {
            std::fs::write(dir.join(name), text)?;
        }
        Ok(())
    }

    #[test]
    fn a_file_tied_to_the_old_baseline_gives_none_and_one_tied_to_the_new_gives_the_event() -> R {
        let (dir, mut core) = setup("rerun")?;
        baseline(&mut core, 2, &view_why("view-1"))?;
        write(&dir, 1)?;
        assert_eq!(rerun(&dir, core.events_after(0), who())?, None);
        write(&dir, 2)?;
        let event = rerun(&dir, core.events_after(0), who())?.ok_or("event")?;
        assert_eq!(event.kind, KIND);
        assert_eq!(
            event.data,
            Some(serde_json::json!({"baseline": 2, "requirements": [1, 3]}))
        );
        write_text(&dir, 2, "")?;
        assert_eq!(rerun(&dir, core.events_after(0), who())?, None);
        core.record(event)?;
        assert_eq!(rerun(&dir, core.events_after(0), who())?, None);
        assert_eq!(stale("p", core.events_after(0)), None);
        Ok(())
    }
}
