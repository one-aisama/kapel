//! Known red and known findings of an existing project, recorded in the journal and replayed (R-112).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_gate::knownfindings::{Entry, KnownFindings};
use kapel_gate::knownred::KnownRed;
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const KIND: &str = "known_red_recorded";
const FINDINGS_KIND: &str = "known_findings_recorded";

/// The field of a findings event that holds the command of the linter.
pub const LINTER_FIELD: &str = "linter";

/// The known red of the project: the names of its latest event; empty when none was recorded.
pub fn known_red(events: &[Recorded], project: &str) -> KnownRed {
    let latest = events.iter().rev().map(Recorded::event);
    let mut own = latest.filter(|e| e.kind == KIND && e.project == project);
    let names = own.find_map(|e| e.data.as_ref()?.get("names")?.as_array().cloned());
    let names: Vec<String> = names
        .iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    KnownRed::from_names(&names)
}

/// The known findings of the project, kept per check: its events are replayed oldest first, and each
/// replaces the entries of the checks it names; empty when none was recorded.
pub fn known_findings(events: &[Recorded], project: &str) -> KnownFindings {
    let mut kept: Vec<Entry> = Vec::new();
    for data in findings_data(events, project) {
        let entries = data.get("entries").and_then(Value::as_array);
        let entries = entries.into_iter().flatten();
        let entries: Vec<Entry> = entries.filter_map(|v| Entry::deserialize(v).ok()).collect();
        let listed = data.get("checks").and_then(Value::as_array);
        let listed = listed.into_iter().flatten().filter_map(Value::as_str);
        let named: BTreeSet<&str> = listed.chain(entries.iter().map(|e| e.check.as_str())).collect();
        kept.retain(|old| !named.contains(old.check.as_str()));
        kept.extend(entries);
    }
    KnownFindings::from_entries(kept)
}

/// The command of the linter whose findings are known, from the latest event that names one.
pub fn linter_command(events: &[Recorded], project: &str) -> Option<String> {
    let named = findings_data(events, project).filter_map(|data| data.get(LINTER_FIELD)?.as_str());
    named.last().map(str::to_owned)
}

/// Whether a baseline of the project was recorded: one of its events lists the checks it covers.
pub fn baseline_recorded(events: &[Recorded], project: &str) -> bool {
    findings_data(events, project).any(|data| data.get("checks").is_some_and(Value::is_array))
}

fn findings_data<'a>(events: &'a [Recorded], project: &'a str) -> impl Iterator<Item = &'a Value> {
    let all = events.iter().map(Recorded::event);
    let own = all.filter(move |e| e.kind == FINDINGS_KIND && e.project == project);
    own.filter_map(|e| e.data.as_ref())
}

/// Journals the failing names of an existing project at a commit; a project that is not registered
/// as existing is refused.
pub fn record_known_red(core: &mut Core, project: &str, commit: &str, names: &[String]) -> Result<(), CoreError> {
    let data = json!({"names": names});
    record(core, commit, draft_in(project, KIND, Role::Program, None, data))
}

/// Journals the known findings of an existing project at a commit; a project that is not
/// registered as existing is refused.
pub fn record_known_findings(
    core: &mut Core,
    project: &str,
    commit: &str,
    known: &KnownFindings,
) -> Result<(), CoreError> {
    record(core, commit, findings_draft(project, known))
}

/// Journals the baseline of the checks of an existing project at a commit, also when they have no
/// findings; a project that is not registered as existing is refused.
pub fn record_baseline_findings(
    core: &mut Core,
    project: &str,
    commit: &str,
    checks: &[String],
    known: &KnownFindings,
) -> Result<(), CoreError> {
    let data = json!({"entries": known.entries(), "checks": checks});
    let event = draft_in(project, FINDINGS_KIND, Role::Program, None, data);
    record(core, commit, event)
}

/// The event of the known findings, not yet recorded.
pub fn findings_draft(project: &str, known: &KnownFindings) -> Event {
    let data = json!({"entries": known.entries()});
    draft_in(project, FINDINGS_KIND, Role::Program, None, data)
}

fn record(core: &mut Core, commit: &str, mut event: Event) -> Result<(), CoreError> {
    let project = event.project.as_str();
    let registered = registry(core.events_after(0))
        .into_iter()
        .find(|r| r.card.name == project);
    if !registered.is_some_and(|r| r.card.kind == ProjectKind::Existing) {
        let refused = if event.kind == FINDINGS_KIND {
            "known findings"
        } else {
            "known red"
        };
        return Err(CoreError::JournalFault(format!(
            "project {project} is not registered as an existing project: its {refused} cannot be recorded"
        )));
    }
    event.commit = Some(commit.to_string());
    core.record(event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_project::card::register;
    use kapel_project::registry::registration_event;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn open(name: &str, kinds: &[(&str, ProjectKind)]) -> Result<Core, Box<dyn std::error::Error>> {
        let dir = TestDir::new("knownredlog", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = Package {
            version: Version(1),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        };
        for (number, (project, kind)) in (1..).zip(kinds) {
            let card = register(number, project, *kind, &package).map_err(|e| format!("{e:?}"))?;
            let who = Who {
                role: Role::Owner,
                session: None,
                env: None,
                model: None,
            };
            core.record(registration_event(&card, who)?)?;
        }
        Ok(core)
    }

    #[test]
    fn the_latest_event_wins() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = open("latest", &[("p", ProjectKind::Existing)])?;
        assert_eq!(known_red(core.events_after(0), "p"), KnownRed::default());
        record_known_red(&mut core, "p", "c1", &names(&["a", "b"]))?;
        record_known_red(&mut core, "p", "c2", &names(&["b"]))?;
        let known = known_red(core.events_after(0), "p");
        assert_eq!(known, KnownRed::from_names(&names(&["b"])));
        let last = core.events_after(0).last().map(|r| r.event().commit.clone());
        assert_eq!(last, Some(Some("c2".to_string())));
        Ok(())
    }

    #[test]
    fn projects_stay_apart() -> Result<(), Box<dyn std::error::Error>> {
        let both = [("p", ProjectKind::Existing), ("q", ProjectKind::Existing)];
        let mut core = open("apart", &both)?;
        record_known_red(&mut core, "p", "c1", &names(&["a"]))?;
        record_known_red(&mut core, "q", "c2", &names(&["z"]))?;
        assert_eq!(
            known_red(core.events_after(0), "p"),
            KnownRed::from_names(&names(&["a"]))
        );
        assert_eq!(
            known_red(core.events_after(0), "q"),
            KnownRed::from_names(&names(&["z"]))
        );
        Ok(())
    }

    #[test]
    fn a_new_project_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = open("refused", &[("fresh", ProjectKind::New)])?;
        let refused = record_known_red(&mut core, "fresh", "c1", &names(&["a"]));
        assert!(refused.is_err_and(|e| e.to_string().contains("fresh") && e.to_string().contains("its known red")));
        let unknown = record_known_red(&mut core, "nobody", "c1", &[]);
        assert!(unknown.is_err());
        assert_eq!(known_red(core.events_after(0), "fresh"), KnownRed::default());
        Ok(())
    }

    fn found(path: &str) -> KnownFindings {
        let output = format!("finding: {path}:3 | B101 assert used\n");
        KnownFindings::from_outputs([("lint", output.as_str())])
    }

    #[test]
    fn the_latest_findings_win() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = open("findings-latest", &[("p", ProjectKind::Existing)])?;
        assert_eq!(known_findings(core.events_after(0), "p"), KnownFindings::default());
        record_known_findings(&mut core, "p", "c1", &found("a.py"))?;
        record_known_findings(&mut core, "p", "c2", &found("b.py"))?;
        assert_eq!(known_findings(core.events_after(0), "p"), found("b.py"));
        let last = core.events_after(0).last().map(|r| r.event().commit.clone());
        assert_eq!(last, Some(Some("c2".to_string())));
        Ok(())
    }

    #[test]
    fn findings_of_projects_stay_apart() -> Result<(), Box<dyn std::error::Error>> {
        let both = [("p", ProjectKind::Existing), ("q", ProjectKind::Existing)];
        let mut core = open("findings-apart", &both)?;
        record_known_findings(&mut core, "p", "c1", &found("a.py"))?;
        record_known_findings(&mut core, "q", "c2", &found("z.py"))?;
        assert_eq!(known_findings(core.events_after(0), "p"), found("a.py"));
        assert_eq!(known_findings(core.events_after(0), "q"), found("z.py"));
        Ok(())
    }

    #[test]
    fn findings_of_a_new_project_are_refused() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = open("findings-refused", &[("fresh", ProjectKind::New)])?;
        let refused = record_known_findings(&mut core, "fresh", "c1", &found("a.py"));
        assert!(
            refused.is_err_and(|e| e.to_string().contains("fresh") && e.to_string().contains("its known findings"))
        );
        assert_eq!(known_findings(core.events_after(0), "fresh"), KnownFindings::default());
        Ok(())
    }

    #[test]
    fn the_draft_of_findings_is_the_recorded_event() -> Result<(), Box<dyn std::error::Error>> {
        let draft = findings_draft("p", &found("a.py"));
        assert_eq!((draft.kind.as_str(), draft.project.as_str()), (FINDINGS_KIND, "p"));
        assert_eq!(draft.commit, None);
        let mut core = open("findings-draft", &[("p", ProjectKind::Existing)])?;
        core.record(draft)?;
        assert_eq!(known_findings(core.events_after(0), "p"), found("a.py"));
        Ok(())
    }

    fn found_by(check: &str, path: &str) -> KnownFindings {
        let output = format!("finding: {path}:3 | B101 assert used\n");
        KnownFindings::from_outputs([(check, output.as_str())])
    }

    #[test]
    fn findings_are_kept_per_check() -> Result<(), Box<dyn std::error::Error>> {
        let mut core = open("findings-per-check", &[("p", ProjectKind::Existing)])?;
        record_known_findings(&mut core, "p", "c1", &found_by("lint", "a.py"))?;
        record_known_findings(&mut core, "p", "c2", &found_by("types", "t.py"))?;
        let mut both = found_by("lint", "a.py").entries();
        both.extend(found_by("types", "t.py").entries());
        let known = known_findings(core.events_after(0), "p");
        assert_eq!(known, KnownFindings::from_entries(both));
        record_known_findings(&mut core, "p", "c3", &found_by("lint", "b.py"))?;
        let mut replaced = found_by("lint", "b.py").entries();
        replaced.extend(found_by("types", "t.py").entries());
        let known = known_findings(core.events_after(0), "p");
        assert_eq!(known, KnownFindings::from_entries(replaced));
        assert!(!baseline_recorded(core.events_after(0), "p"));
        Ok(())
    }

    #[test]
    fn an_empty_baseline_counts_as_recorded() -> Result<(), Box<dyn std::error::Error>> {
        let both = [("p", ProjectKind::Existing), ("q", ProjectKind::Existing)];
        let mut core = open("findings-baseline", &both)?;
        record_known_findings(&mut core, "p", "c1", &found_by("lint", "a.py"))?;
        let none = KnownFindings::default();
        record_baseline_findings(&mut core, "p", "c2", &names(&["lint"]), &none)?;
        assert!(baseline_recorded(core.events_after(0), "p"));
        assert!(!baseline_recorded(core.events_after(0), "q"));
        assert_eq!(known_findings(core.events_after(0), "p"), none);
        Ok(())
    }
}
