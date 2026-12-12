//! The findings of the checks of an existing project, recorded as known at the Skeleton step (R-112).

use std::collections::BTreeSet;

use crate::knownlint::known_of_linter;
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
use kapel_wire::knownredlog::{LINTER_FIELD, findings_draft};
use kapel_wire::plan::plan_change_event;
use serde_json::json;

/// For an existing project: takes off `failed` each red check whose findings all have a key, and counts a red linter
/// as passed (a unit gate judges it on the changed files). Changes nothing when a check remains that refuses the step.
/// `tip` is the commit the outputs were read at. Gives the events to journal when the step passes: the
/// known findings and one plan item with parent R-112 for each (check, path) and for the linter.
pub(crate) fn excuse(
    files: &ProjectFiles,
    events: &[Recorded],
    skeleton: &mut Skeleton,
    failed: &mut Vec<String>,
    outputs: &[RedOutput],
    tip: &str,
) -> Vec<NewEvent> {
    let name = &files.file.name;
    let existing = registry(events)
        .iter()
        .any(|found| &found.card.name == name && found.card.kind == ProjectKind::Existing);
    if !existing {
        return Vec::new();
    }
    let mut recorded = Vec::new();
    let mut remaining = failed.clone();
    remaining.retain(|id| {
        let Some(red) = outputs.iter().find(|red| red.check.as_ref() == Some(id)) else {
            return true;
        };
        let found = findings(&red.output).len();
        let known = found > 0 && keys(id, &red.output).len() == found;
        if known {
            recorded.push((id.clone(), red.output.as_str()));
        }
        !known
    });
    if !remaining.is_empty() {
        return Vec::new();
    }
    failed.clear();
    let checked = KnownFindings::from_outputs(recorded.iter().map(|(id, output)| (id.as_str(), *output)));
    let linter_red = skeleton
        .linter
        .as_ref()
        .filter(|run| run.outcome == Some(RunOutcome::Red));
    let linted = outputs.iter().find(|red| red.check.is_none());
    let linted = linter_red
        .zip(linted)
        .and_then(|(run, red)| Some((run.command.clone(), known_of_linter(&files.repo, tip, &red.output)?)));
    let entries = checked.entries().into_iter();
    let places: BTreeSet<(String, String)> = entries.map(|entry| (entry.check, entry.path)).collect();
    let mut titles: Vec<String> = places
        .iter()
        .map(|(check, path)| format!("{check} in {path}"))
        .collect();
    let mut drafts = Vec::new();
    let lint_entries = linted.iter().flat_map(|(_, known)| known.entries());
    let known = KnownFindings::from_entries(checked.entries().into_iter().chain(lint_entries));
    if !known.entries().is_empty() {
        let mut draft = findings_draft(name, &known);
        if let Some(data) = &mut draft.data {
            data[COMMIT] = json!(tip);
            if let Some((command, _)) = &linted {
                data[LINTER_FIELD] = json!(command);
            }
        }
        drafts.push(draft);
    }
    let linter = skeleton.linter.as_mut();
    if let Some(linter) = linter.filter(|run| run.outcome == Some(RunOutcome::Red))
        && outputs.iter().any(|red| red.check.is_none())
    {
        linter.outcome = Some(RunOutcome::Green);
        titles.push("linter".to_owned());
    }
    let last = events.last().map_or(0, |recorded| recorded.event().seq);
    for (index, title) in titles.iter().enumerate() {
        let id = format!("known-red-check-{last}-{index}");
        let parent = ["kapel:R-112".to_owned()];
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

/// Holds the commit of the known findings in the data of a [`NewEvent`], which has no field for it.
const COMMIT: &str = "commit";

/// The journal event of an event a step handed back; the known findings get their commit.
pub(crate) fn event_of(mut new: NewEvent, seq: u64) -> Event {
    let held = new
        .data
        .as_object_mut()
        .filter(|_| new.kind == "known_findings_recorded");
    let commit = held.and_then(|data| data.remove(COMMIT));
    let mut event = new.into_event(seq);
    event.commit = commit.and_then(|commit| commit.as_str().map(str::to_owned));
    event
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
    use super::event_of;
    use crate::unitdirs::main_tip;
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
        let scan = "echo 'finding: a.py:3 | B101 assert used'; exit 1";
        let cases = [
            ("old", ProjectKind::Existing, "true"),
            ("new", ProjectKind::New, "true"),
            ("silent", ProjectKind::Existing, "echo failed; exit 1"),
            ("keyless", ProjectKind::Existing, "echo 'finding: no place'; exit 1"),
        ];
        for (tag, kind, other) in cases {
            let check = |(id, run): (&str, &str)| Element {
                id: id.into(),
                kind: ElementKind::Check,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: format!("#kapel step: skeleton\n{run}"),
            };
            let (dir, events) = skeleton_dir(
                &format!("known-findings-{tag}"),
                kind,
                [("scan", scan), ("other", other)].map(check).into(),
            )?;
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
            if tag != "old" {
                let refused = if other == "true" { "scan" } else { "other" };
                assert!(result.is_err_and(|error| error.contains(refused) && error.contains("Red(Linter)")));
                assert!(journal.is_empty());
                continue;
            }
            result?;
            let kinds: Vec<&str> = journal.iter().map(|event| event.kind.as_str()).collect();
            assert_eq!(kinds, ["known_findings_recorded", "plan_change", "plan_change"]);
            assert_eq!(journal[0].data["entries"][0]["path"], "a.py");
            let first = event_of(journal.remove(0), 1);
            assert_eq!(first.commit, main_tip(&dir.0, "main"));
            for (event, title) in journal.iter().zip(["scan in a.py", "linter"]) {
                assert_eq!(event.data["parent"], json!(["kapel:R-112"]));
                assert_eq!(event.data["title"], format!("Fix known red: {title}"));
            }
        }
        Ok(())
    }
}
