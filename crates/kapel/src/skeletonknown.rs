//! The findings of the checks of an existing project, recorded as known at the Skeleton step (R-112).

use std::collections::BTreeSet;

use crate::projectfiles::ProjectFiles;
use crate::skeletonrun::RedOutput;
use kapel_gate::knownfindings::{KnownFindings, keys};
use kapel_gate::place::findings;
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_model::outcome::RunOutcome;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_project::skeleton::Skeleton;
use kapel_sessions::NewEvent;
use kapel_wire::knownredlog::findings_draft;
use kapel_wire::plan::plan_change_event;
use serde_json::json;

/// For an existing project: takes off `failed` each red check whose findings all have a key, and counts a red linter
/// as passed (a unit gate judges it on the changed files). Gives the events to journal when the step passes: the
/// known findings and one plan item with parent R-112 for each (check, path) and for the linter.
pub(crate) fn excuse(
    files: &ProjectFiles,
    events: &[Recorded],
    skeleton: &mut Skeleton,
    failed: &mut Vec<String>,
    outputs: &[RedOutput],
) -> Vec<NewEvent> {
    let name = &files.file.name;
    let existing = registry(events)
        .iter()
        .any(|found| &found.card.name == name && found.card.kind == ProjectKind::Existing);
    if !existing {
        return Vec::new();
    }
    let mut recorded = Vec::new();
    failed.retain(|id| {
        // The output of the linter comes first, so a check of the same name is found from the end.
        let Some(red) = outputs.iter().rev().find(|red| &red.id == id) else {
            return true;
        };
        let found = findings(&red.output).len();
        let known = found > 0 && keys(id, &red.output).len() == found;
        if known {
            recorded.push((id.as_str().to_owned(), red.output.as_str()));
        }
        !known
    });
    let known = KnownFindings::from_outputs(recorded.iter().map(|(id, output)| (id.as_str(), *output)));
    let entries = known.entries().into_iter();
    let places: BTreeSet<(String, String)> = entries.map(|entry| (entry.check, entry.path)).collect();
    let mut titles: Vec<String> = places
        .iter()
        .map(|(check, path)| format!("{check} in {path}"))
        .collect();
    let mut drafts = Vec::new();
    if !titles.is_empty() {
        drafts.push(findings_draft(name, &known));
    }
    let linter = skeleton.linter.as_mut();
    if let Some(linter) = linter.filter(|run| run.outcome == Some(RunOutcome::Red))
        && outputs.first().is_some_and(|red| red.id == "linter")
    {
        linter.outcome = Some(RunOutcome::Green);
        titles.push("linter".to_owned());
    }
    let last = events.last().map_or(0, |recorded| recorded.event().seq);
    for (index, title) in titles.iter().enumerate() {
        let id = format!("known-red-check-{last}-{index}");
        let parent = ["R-112".to_owned()];
        let mut event = plan_change_event(name, "added", &id, &parent, Role::Program);
        if let Some(data) = &mut event.data {
            data["title"] = json!(format!("Fix known red: {title}"));
            data["wave"] = json!(files.plan.wave);
            data["view"] = json!(false);
        }
        drafts.push(event);
    }
    drafts.into_iter().map(new_event).collect()
}

fn new_event(event: Event) -> NewEvent {
    NewEvent {
        kind: event.kind,
        project: event.project,
        who: event.who,
        device: String::new(),
        package_version: event.package_version,
        data: event.data.unwrap_or_default(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use crate::wire_skeleton::tests::commit_skeleton;
    use crate::wire_steps::tests::skeleton_dir;
    use crate::wire_steps::{StepEnv, record_step_journaled};
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_journal::Who;
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::template::Step;
    use kapel_runs::local::Limiter;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn red_checks_and_linter_are_known_for_an_existing_project_only() -> Result<(), Box<dyn std::error::Error>> {
        for (tag, kind) in [("old", ProjectKind::Existing), ("new", ProjectKind::New)] {
            let check = Element {
                id: "scan".into(),
                kind: ElementKind::Check,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "#kapel step: skeleton\necho 'finding: a.py:3 | B101 assert used'; exit 1".into(),
            };
            let (dir, events) = skeleton_dir(&format!("known-findings-{tag}"), kind, vec![check])?;
            commit_skeleton(&dir.0, ["true", "echo old; exit 1", "true"])?;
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
            let result = record_step_journaled(&dir.0, &events, who, Step::Skeleton, &env, to);
            if kind == ProjectKind::New {
                assert!(result.is_err_and(|error| error.contains("scan")));
                assert!(journal.is_empty());
                continue;
            }
            result?;
            let kinds: Vec<&str> = journal.iter().map(|event| event.kind.as_str()).collect();
            assert_eq!(kinds, ["known_findings_recorded", "plan_change", "plan_change"]);
            assert_eq!(journal[0].data["entries"][0]["path"], "a.py");
            for (event, title) in journal[1..].iter().zip(["scan in a.py", "linter"]) {
                assert_eq!(event.data["parent"], json!(["R-112"]));
                assert_eq!(event.data["title"], format!("Fix known red: {title}"));
            }
        }
        Ok(())
    }
}
