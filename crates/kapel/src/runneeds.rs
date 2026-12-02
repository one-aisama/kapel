//! The requirements and kind of a run, read strictly; a refused run is journaled (R-065, R-069).

use kapel_core::core::Core;
use kapel_runs::run::{RequirementError, Requirements, RunId, RunKind};
use serde_json::{Value, json};

use crate::recover::program_event;

/// Reads the requirements the center put on a run; an empty text asks for nothing. A refused
/// document records `run_refused`, makes no inbox item and gives `None`: the run is not listed.
pub fn needs_of(core: &mut Core, project: &str, run: RunId, unit: &str, text: &str) -> Option<Requirements> {
    if text.is_empty() {
        return Some(Requirements::default());
    }
    let reason = match Requirements::from_json(text) {
        Ok(needs) => return Some(needs),
        Err(RequirementError::Unknown { field }) => format!("unknown requirement field `{field}`"),
        Err(RequirementError::Invalid(why)) => format!("bad requirements: {why}"),
    };
    let mut refused = program_event(project, "run_refused", Some(unit));
    refused.run = Some(run.0.to_string());
    refused.data = Some(json!({"reason": reason}));
    drop(core.record(refused));
    None
}

/// The run kind of this name, from the closed list; `None` for any other name.
pub fn kind_of(name: &str) -> Option<RunKind> {
    serde_json::from_value(Value::String(name.to_owned())).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_runs::list::{Run, RunList};
    use kapel_runs::run::{Os, ProjectId};

    #[test]
    fn an_unknown_field_refuses_the_run_in_the_journal_without_an_inbox_item() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = std::env::temp_dir().join(format!("kapel-runneeds-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut list = RunList::default();
        let needs = needs_of(&mut core, "p", RunId(7), "U-1", r#"{"os":"linux","gpu":"big"}"#);
        assert_eq!(needs, None);
        if let Some(requirements) = needs {
            list.enqueue(Run {
                id: RunId(7),
                project: ProjectId("p".to_owned()),
                kind: RunKind::Short,
                requirements,
                enqueued_at: 0,
            });
        }
        assert!(list.runs().is_empty());
        let events = core.events_after(0);
        let kinds: Vec<_> = events.iter().map(|r| r.event().kind.as_str()).collect();
        assert!(!kinds.iter().any(|k| k.starts_with("inbox_item")));
        let refused: Vec<_> = events
            .iter()
            .map(|r| r.event())
            .filter(|e| e.kind == "run_refused")
            .collect();
        assert_eq!(refused.len(), 1);
        let event = refused[0];
        assert_eq!(
            (event.project.as_str(), event.unit.as_deref(), event.run.as_deref()),
            ("p", Some("U-1"), Some("7"))
        );
        assert_eq!(event.data, Some(json!({"reason": "unknown requirement field `gpu`"})));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_known_document_gives_sorted_programs_and_a_bad_value_is_named() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-runneeds-ok-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = r#"{"os":"windows","programs":["git","cargo","git"],"min_memory_mb":512}"#;
        let expected = Requirements {
            os: Some(Os::Windows),
            programs: vec!["cargo".to_owned(), "git".to_owned()],
            min_memory_mb: 512,
            device: None,
        };
        assert_eq!(needs_of(&mut core, "p", RunId(1), "U-1", text), Some(expected));
        assert_eq!(
            needs_of(&mut core, "p", RunId(2), "U-1", ""),
            Some(Requirements::default())
        );
        assert!(core.events_after(0).iter().all(|r| r.event().kind != "run_refused"));
        assert_eq!(needs_of(&mut core, "p", RunId(3), "U-1", r#"{"os":"beos"}"#), None);
        let named = core.events_after(0).iter().any(|r| {
            let data = r.event().data.as_ref();
            data.is_some_and(|d| d["reason"].as_str().is_some_and(|why| why.contains("beos")))
        });
        assert!(named);
        assert_eq!((kind_of("long"), kind_of("forever")), (Some(RunKind::Long), None));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
