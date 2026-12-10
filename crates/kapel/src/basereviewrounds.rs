//! Counts the failed Base version and Structure reviews of a project since that step last passed (for Structure also since structure_updated) (R-109, R-028, R-027).

use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_project::template::Step;
use kapel_wire::settingslog::settings_from_events;

/// The kind of the event of one failed Structure review.
pub const STRUCTURE_FAILED: &str = "structure_review_failed";

/// The `base_review_failed` events of `project` after its last done Base version step.
pub fn failed_rounds(events: &[Recorded], project: &str) -> usize {
    rounds_since(events, project, Step::BaseVersion, "base_review_failed")
}

/// The `structure_review_failed` events of `project` after its last done Structure step.
pub fn structure_failed_rounds(events: &[Recorded], project: &str) -> usize {
    rounds_since(events, project, Step::Structure, STRUCTURE_FAILED)
}

/// The `rebaseline_refused` events of `project` after its latest `baseline_made`, whatever the text.
pub fn rebaseline_failed_rounds(events: &[Recorded], project: &str) -> usize {
    let mine = events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.project == project);
    mine.fold(0, |count, event| match event.kind.as_str() {
        "baseline_made" => 0,
        "rebaseline_refused" => count + 1,
        _ => count,
    })
}

/// Whether `failed` rounds have reached the setting `base_review_rounds`, which both reviews share.
pub fn at_limit(events: &[Recorded], project: &str, failed: usize) -> bool {
    let rounds = "base_review_rounds";
    let settings = settings_from_events(events, project).ok();
    let limit = settings
        .and_then(|s| s.get(rounds))
        .or_else(|| Settings::default_of(rounds));
    failed > 0 && u64::try_from(failed).ok() >= limit
}

fn rounds_since(events: &[Recorded], project: &str, step: Step, kind: &str) -> usize {
    let done = |event: &kapel_journal::Event| {
        let named = |d: &serde_json::Value| d["step"] == serde_json::json!(step);
        let structure_updated = step == Step::Structure && event.kind == crate::structurerun::KIND;
        structure_updated || (event.kind == "project_step_done" && event.data.as_ref().is_some_and(named))
    };
    events
        .iter()
        .map(Recorded::event)
        .filter(|event| event.project == project)
        .fold(0, |count, event| match event {
            event if done(event) => 0,
            event if event.kind == kind => count + 1,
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

    #[test]
    fn rebaseline_rounds_count_refusals_of_the_project_since_the_latest_baseline()
    -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-rebase-rounds-{}.jsonl", std::process::id()));
        let mut journal = Journal::open(&path)?;
        let made = |kind: &str, project| Event {
            kind: kind.into(),
            ..step_event(project, Step::Stack, who())
        };
        for (kind, project) in [
            ("rebaseline_refused", "demo"),
            ("baseline_made", "demo"),
            ("rebaseline_refused", "demo"),
            ("rebaseline_refused", "other"),
            ("rebaseline_refused", "demo"),
        ] {
            journal.append(made(kind, project))?;
        }
        let events = read_all(&path)?.events;
        std::fs::remove_file(&path)?;
        assert_eq!(rebaseline_failed_rounds(&events, "demo"), 2);
        assert_eq!(rebaseline_failed_rounds(&events, "other"), 1);
        assert_eq!(rebaseline_failed_rounds(&events[..2], "demo"), 0);
        Ok(())
    }
}
