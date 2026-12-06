//! Counts the failed Base version reviews of a project since its baseline step last passed (R-109, R-028).

use kapel_journal::Recorded;
use kapel_project::template::Step;

/// The `base_review_failed` events of `project` after its last done Base version step.
pub fn failed_rounds(events: &[Recorded], project: &str) -> usize {
    let done = |event: &kapel_journal::Event| {
        event.kind == "project_step_done"
            && event
                .data
                .as_ref()
                .is_some_and(|d| d["step"] == serde_json::json!(Step::BaseVersion))
    };
    events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.project == project)
        .fold(0, |count, event| match event {
            event if done(event) => 0,
            event if event.kind == "base_review_failed" => count + 1,
            _ => count,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::{Event, Journal, Who, read_all};
    use kapel_model::Role;
    use kapel_project::steplog::step_event;

    fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    #[test]
    fn rounds_count_failed_reviews_of_the_project_since_the_last_base_version() -> Result<(), Box<dyn std::error::Error>>
    {
        let path = std::env::temp_dir().join(format!("kapel-rounds-{}.jsonl", std::process::id()));
        let mut journal = Journal::open(&path)?;
        let failed = |project| Event {
            kind: "base_review_failed".into(),
            ..step_event(project, Step::BaseVersion, who())
        };
        for event in [
            failed("demo"),
            failed("other"),
            step_event("demo", Step::BaseVersion, who()),
            failed("demo"),
            failed("demo"),
            step_event("demo", Step::Stack, who()),
        ] {
            journal.append(event)?;
        }
        let events = read_all(&path)?.events;
        std::fs::remove_file(&path)?;
        assert_eq!(failed_rounds(&events, "demo"), 2);
        assert_eq!(failed_rounds(&events, "other"), 1);
        assert_eq!(failed_rounds(&events[..2], "demo"), 1);
        Ok(())
    }
}
